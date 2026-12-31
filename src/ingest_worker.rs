//! Ingest Worker (docs/archive/search-metadata/search-expansion-design.md §7.5, §5.6)。
//!
//! Walker が返した `to_ingest` / `to_delete` キューを受け取り、以下を行う:
//!
//! 1. **メタ抽出 + IndexDoc 構築**: `ingest_text::build_per_source_*` を呼んで
//!    `IndexDoc` を作る。説明文の SQLite は読み取り専用で参照する。
//! 2. **Tantivy にバッファリング**: `IndexDoc` を `batch_upserts` に積み、削除候補は
//!    `batch_deletes` に積む。
//! 3. **バッチ境界で Tantivy commit + reader reload** (`writer.batch(commit=true,
//!    reload=true)`)
//! 4. **commit 成功後に SQLite を更新**: 投入済みの `(path, kind, mtime, size)` を
//!    `upsert_meta_ok` で `status=Ok` 直書き、削除済みの path を `delete_paths` で
//!    物理削除。
//!
//! 順序不変条件: SQLite の書き込みは Tantivy commit が成功したフレームのみ実施する
//! (Tantivy First)。FS/SQLite の走査は Tantivy の欠落を証明・補修しない。
//! 書込/reload失敗は共通reporterのログ+通知+durable pendingから次回起動の再構築へ渡す。
//!
//! ## バッチサイズ
//!
//! 100 件 or 5 秒のどちらか先に来た方でコミット。IndexWriter::commit() は fsync を伴うため
//! 1 件ずつ commit すると極端に遅くなる。設計ドキュメント §7.5 参照。
//!
//! ## I/O 優先度
//!
//! `GlobalIoSemaphore` で UI スレッドの読み取り (サムネロード等) と競合しないよう
//! Low 優先度で I/O する。HDD の場合は事実上シリアル化される。
//!
//! ## キャンセル
//!
//! `Arc<AtomicBool>` でいつでも中断可能。Tantivy commit 前に中断された分は SQLite に
//! 反映していないので、次回起動時の walker で「FS にあるが SQLite に無い」
//! として再 `to_ingest` 候補に拾われる。
//!
//! ## v1 スコープ
//!
//! - FS 上の画像 / PDF ファイル / 動画ファイルの ingest
//! - 書庫・フォルダは説明文のある本だけ Filename + AiCaption を取り込む (U17)。
//!   書庫内部は読み込まない (docs/search-container-item-redesign.md §3.2)。
//! - PDFium document info の取り込みは §16 step 17 (別モジュール)

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::ai_caption_db::CaptionDb;
#[cfg(test)]
use crate::fts_index;
use crate::fts_index::{Container, FtsIndex, IndexDoc, IndexKind};
use crate::fts_meta::FtsMetaDb;
use crate::indexer_progress::ProgressReporter;
use crate::io_semaphore::{GlobalIoSemaphore, IoPriority};
use crate::search_walker::{CandidateFile, CandidateKind};

/// バッチサイズ / タイムアウト (§7.5)
pub const BATCH_FLUSH_COUNT: usize = 100;
pub const BATCH_FLUSH_INTERVAL: Duration = Duration::from_secs(5);

/// Ingest 結果サマリ (進捗表示 / テスト向け)。
#[derive(Default, Debug, Clone)]
pub struct IngestStats {
    pub ingested_ok: usize,
    pub ingested_failed: usize,
    pub deleted: usize,
    pub skipped_unsupported: usize,
    /// 未読の派生テキストを反映済みにしないためのバッチ単位の診断。
    pub derived_text_read_errors: usize,
    /// Counted metadata I/O only; excludes FFmpeg, PDFium and derived text DB reads.
    pub metadata_bytes_read: u64,
    /// Ingest candidates with at least one counted byte (sidecar included), once per candidate.
    pub metadata_files_read: usize,
    pub cancelled: bool,
}

impl IngestStats {
    fn record_metadata_read(&mut self, bytes_read: u64) {
        self.metadata_bytes_read = self.metadata_bytes_read.saturating_add(bytes_read);
        self.metadata_files_read += usize::from(bytes_read > 0);
    }
}

/// 単一お気に入りに対する ingest セッション。
///
/// 呼び出し側 (Indexer Supervisor) は以下の流れで使う:
/// ```ignore
/// let session = IngestSession::new(fav_id, fav_root, &meta_db, &index)
///     .with_activity_gate(&activity_gate);
/// let writer = index.writer()?;
/// let stats = session.apply(scan_result, &writer, &io_sem, &cancel)?;
/// // writer drop で最終 commit
/// ```
///
/// `IndexWriter` はセッション跨ぎで使い回すこと (Tantivy の推奨)。
pub struct IngestSession<'a> {
    pub favorite_id: Uuid,
    pub favorite_root: PathBuf,
    pub(crate) list_place: PathBuf,
    pub meta_db: &'a FtsMetaDb,
    pub fts: &'a FtsIndex,
    /// UI 操作中は ingest を一時停止するためのゲート (2026-04)。
    /// `None` なら停止しない (単体テスト用)。
    pub activity_gate: Option<&'a crate::activity_gate::ActivityGate>,
    pub derived_text_paths: crate::derived_text::DerivedTextPaths,
    derived_readers: Vec<(
        crate::derived_text::DerivedTextKind,
        Result<Option<crate::derived_text::Reader>, String>,
    )>,
    derived_text_read_errors: Cell<usize>,
}

impl<'a> IngestSession<'a> {
    pub fn new(
        favorite_id: Uuid,
        favorite_root: PathBuf,
        meta_db: &'a FtsMetaDb,
        fts: &'a FtsIndex,
    ) -> Self {
        Self::new_with_caption_db_path(
            favorite_id,
            favorite_root,
            meta_db,
            fts,
            CaptionDb::db_path(),
        )
    }

    /// Use the manager's store location before opening any connection (also for new_at).
    pub fn new_with_caption_db_path(
        favorite_id: Uuid,
        favorite_root: PathBuf,
        meta_db: &'a FtsMetaDb,
        fts: &'a FtsIndex,
        caption_db_path: PathBuf,
    ) -> Self {
        Self::new_with_derived_text_paths(
            favorite_id,
            favorite_root,
            meta_db,
            fts,
            crate::derived_text::DerivedTextPaths::with_caption_path(caption_db_path),
        )
    }

    pub fn new_with_derived_text_paths(
        favorite_id: Uuid,
        favorite_root: PathBuf,
        meta_db: &'a FtsMetaDb,
        fts: &'a FtsIndex,
        paths: crate::derived_text::DerivedTextPaths,
    ) -> Self {
        let derived_readers = paths.iter().map(|(kind, _)| (kind, Ok(None))).collect();
        let mut session = Self {
            favorite_id,
            list_place: favorite_root.clone(),
            favorite_root,
            meta_db,
            fts,
            activity_gate: None,
            derived_text_paths: paths,
            derived_readers,
            derived_text_read_errors: Cell::new(0),
        };
        session.reopen_derived_text_connections();
        session
    }

    pub fn reopen_derived_text_connection(
        &mut self,
        kind: crate::derived_text::DerivedTextKind,
    ) -> bool {
        let entry = self
            .derived_readers
            .iter_mut()
            .find(|(candidate, _)| *candidate == kind)
            .unwrap();
        if !matches!(entry.1, Ok(Some(_))) {
            entry.1 = crate::derived_text::Reader::open(kind, self.derived_text_paths.path(kind))
                .map_err(|error| {
                    crate::logger::log(format!("ingest: opening {kind:?} failed: {error}"));
                    error.to_string()
                });
        }
        matches!(entry.1, Ok(Some(_)))
    }

    pub fn reopen_derived_text_connections(&mut self) {
        for store in crate::derived_text::stores() {
            self.reopen_derived_text_connection(store.derived_text.unwrap());
        }
    }

    pub fn reopen_caption_connection(&mut self) -> bool {
        self.reopen_derived_text_connection(crate::derived_text::DerivedTextKind::Caption)
    }

    pub(crate) fn caption_reader_failed(&self) -> bool {
        self.derived_readers.iter().any(|(kind, reader)| {
            *kind == crate::derived_text::DerivedTextKind::Caption && reader.is_err()
        })
    }

    pub(crate) fn caption_db(&self) -> Option<&CaptionDb> {
        self.derived_readers
            .iter()
            .find_map(|(_, reader)| match reader {
                Ok(Some(crate::derived_text::Reader::Caption(db))) => Some(db),
                _ => None,
            })
    }

    pub fn with_caption_db_path(self, path: PathBuf) -> Self {
        let mut next = Self::new_with_derived_text_paths(
            self.favorite_id,
            self.favorite_root,
            self.meta_db,
            self.fts,
            crate::derived_text::DerivedTextPaths::with_caption_path(path),
        )
        .with_optional_activity_gate(self.activity_gate);
        next.list_place = self.list_place;
        next
    }

    fn with_optional_activity_gate(
        mut self,
        gate: Option<&'a crate::activity_gate::ActivityGate>,
    ) -> Self {
        self.activity_gate = gate;
        self
    }

    fn derived_text(&self, kind: crate::derived_text::DerivedTextKind, key: &str) -> String {
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let entry = &self
            .derived_readers
            .iter()
            .find(|(candidate, _)| *candidate == kind)
            .unwrap()
            .1;
        let result = match entry {
            Ok(Some(reader)) => reader.text(key).map_err(|error| error.to_string()),
            Ok(None) => Ok(String::new()),
            Err(error) => Err(error.clone()),
        };
        if let Some(started) = started {
            crate::perf::event(
                "ingest",
                "derived_text_read",
                Some(key),
                0,
                &[
                    ("store", kind.descriptor().file.into()),
                    ("success", result.is_ok().into()),
                    ("text_bytes", result.as_ref().map_or(0, String::len).into()),
                    ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
                ],
            );
        }
        result.unwrap_or_else(|error| {
            crate::logger::log(format!(
                "ingest: reading {kind:?} for {key} failed: {error}"
            ));
            self.derived_text_read_errors
                .set(self.derived_text_read_errors.get() + 1);
            String::new()
        })
    }

    /// ActivityGate を設定する。ingest の各ファイル処理前にこのゲートで待つ。
    pub fn with_activity_gate(mut self, gate: &'a crate::activity_gate::ActivityGate) -> Self {
        self.activity_gate = Some(gate);
        self
    }

    /// Build bounded sub-batches, commit and reload Tantivy, then publish matching SQLite rows.
    /// Cancellation can abandon an already submitted reply; its job stays in dispatcher order.
    /// Writer, reader reload and SQLite errors are returned rather than logged as success.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &self,
        to_ingest: Vec<CandidateFile>,
        to_delete: Vec<String>,
        writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
        io_sem: &GlobalIoSemaphore,
        priority: IoPriority,
        cancel: &AtomicBool,
        progress: Option<&ProgressReporter>,
    ) -> tantivy::Result<IngestStats> {
        use crate::fts_writer_dispatcher::WriterPriority;

        self.derived_text_read_errors.set(0);
        let mut stats = IngestStats::default();
        let mut batch_upserts: Vec<IndexDoc> = Vec::with_capacity(BATCH_FLUSH_COUNT);
        let mut batch_deletes: Vec<String> = Vec::new();
        // ingest 候補のメタ情報。Tantivy commit が成功した後に upsert_meta_ok で
        // SQLite に書く (Tantivy First 順序)。クラッシュ時は SQLite に行が無いので
        // walker の FS/SQLite 比較で再 ingest 候補に拾われる。
        let mut pending_ok_meta: Vec<(String, IndexKind, i64, i64)> = Vec::new();
        let mut last_flush = Instant::now();
        let ingest_total = to_ingest.len();
        let delete_total = to_delete.len();

        // sub-batch を dispatcher に投げて Tantivy commit 後に SQLite を更新するヘルパ。
        // ingest: Tantivy commit → SQLite upsert_meta_ok (status=Ok)
        // delete: Tantivy commit → SQLite delete_paths
        // commit/reload failure は dispatcher が返信前に報告する。
        // SQLite failure はここがorigin。一度だけ報告し、runtimeでwipe/retryしない。
        let flush_batch = |batch_upserts: &mut Vec<IndexDoc>,
                           batch_deletes: &mut Vec<String>,
                           pending_ok_meta: &mut Vec<(String, IndexKind, i64, i64)>|
         -> tantivy::Result<bool> {
            if batch_upserts.is_empty() && batch_deletes.is_empty() {
                return Ok(true);
            }
            if cancel.load(Ordering::Relaxed) {
                batch_upserts.clear();
                batch_deletes.clear();
                pending_ok_meta.clear();
                return Ok(false);
            }
            let upserts = std::mem::take(batch_upserts);
            let deletes = std::mem::take(batch_deletes);
            let deletes_for_sqlite = deletes.clone();
            let ok_meta = std::mem::take(pending_ok_meta);
            let completed = writer.batch_cancellable(
                upserts,
                deletes,
                true,
                true,
                WriterPriority::Background,
                cancel,
            )?;
            if !completed {
                return Ok(false);
            }
            // ここに来た時点で Tantivy commit + reader reload が完了している。
            // SQLite 側を Tantivy に合わせて更新する。
            for (key, kind, mtime, file_size) in &ok_meta {
                self.meta_db
                    .upsert_meta_ok(
                        key,
                        self.favorite_id,
                        &self.favorite_root,
                        *kind,
                        *mtime,
                        *file_size,
                    )
                    .map_err(|e| {
                        writer.report_failure(
                            &format!("ingest favorite={} upsert_meta_ok({key})", self.favorite_id),
                            &e,
                        );
                        tantivy::TantivyError::SystemError(format!(
                            "ingest: upsert_meta_ok({key}) failed: {e}"
                        ))
                    })?;
            }
            if !deletes_for_sqlite.is_empty() {
                self.meta_db
                    .delete_paths(&deletes_for_sqlite)
                    .map_err(|e| {
                        writer.report_failure(
                            &format!(
                                "ingest favorite={} delete_paths batch={}",
                                self.favorite_id,
                                deletes_for_sqlite.len()
                            ),
                            &e,
                        );
                        tantivy::TantivyError::SystemError(format!(
                            "ingest: delete_paths failed: {e}"
                        ))
                    })?;
            }
            Ok(true)
        };

        // === 1. 削除フェーズ ===
        for (i, path) in to_delete.iter().enumerate() {
            // UI 操作中なら ActivityGate 経由で待機。cancel が立てば即抜ける。
            if crate::activity_gate::wait_and_check_cancel(self.activity_gate, cancel) {
                stats.cancelled = true;
                break;
            }
            if let Some(p) = progress {
                p.set_msg_and_count(
                    format!("削除 ({}/{}) {}", i + 1, delete_total, path),
                    (i + 1) as u64,
                    delete_total as u64,
                );
            }
            batch_deletes.push(path.clone());
            stats.deleted += 1;

            if self.batch_should_flush(batch_upserts.len(), batch_deletes.len(), last_flush) {
                if !flush_batch(&mut batch_upserts, &mut batch_deletes, &mut pending_ok_meta)? {
                    stats.cancelled = true;
                    break;
                }
                last_flush = Instant::now();
            }
        }

        if stats.cancelled {
            return Ok(stats);
        }

        // === 2. Ingest フェーズ ===
        for (i, cand) in to_ingest.into_iter().enumerate() {
            if crate::activity_gate::wait_and_check_cancel(self.activity_gate, cancel) {
                stats.cancelled = true;
                break;
            }
            if let Some(p) = progress {
                let display = cand
                    .abs_path
                    .strip_prefix(&self.favorite_root)
                    .unwrap_or(&cand.abs_path)
                    .display()
                    .to_string();
                p.set_msg_and_count(
                    format!("取込 ({}/{}) {}", i + 1, ingest_total, display),
                    (i + 1) as u64,
                    ingest_total as u64,
                );
            }
            let Some(_permit) = io_sem.acquire_cancellable(priority, cancel) else {
                stats.cancelled = true;
                break;
            };
            let built = match cand.kind {
                CandidateKind::Image => self.build_doc_for_image(&cand, &mut stats),
                CandidateKind::Pdf => self.build_doc_for_pdf(&cand),
                CandidateKind::Video => self.build_doc_for_video(&cand, &mut stats),
                CandidateKind::Audio => self.build_doc_for_audio(&cand),
                CandidateKind::Book(_) => self.build_doc(
                    &cand,
                    Container::Fs,
                    cand.kind.index_kind(),
                    crate::ingest_text::build_per_source_for_filename(&cand.abs_path),
                ),
            };
            drop(_permit);
            match built {
                Ok(doc) => {
                    // fts_meta には **差分用** 署名 (画像 + サイドカーを織り込んだ diff_mtime/
                    // diff_size) を保存する。walker の FS/SQLite comparison がこれと比較してサイドカーの
                    // 追加/編集/削除を検出する。Tantivy doc 側 (`doc.mtime`) は画像本体の mtime の
                    // ままで、日付ソートはサイドカー編集時刻に引きずられない (docs §14-4)。
                    pending_ok_meta.push((
                        cand.key.clone(),
                        doc.kind,
                        cand.diff_mtime,
                        cand.diff_size,
                    ));
                    batch_upserts.push(doc);
                    stats.ingested_ok += 1;
                }
                Err(e) => {
                    crate::logger::log(format!("ingest: {:?} build failed: {e}", cand.abs_path));
                    // build 失敗時は Tantivy 投入も SQLite 書き込みも行わない。
                    // 次回起動の walker が「DB に無い」として再 ingest 候補に乗せる。
                    // 同じファイルが毎回失敗する場合は毎回再試行されるが、abusive な
                    // 失敗 (例: 壊れた画像) は実害が限定的なので retry 抑制は持たない。
                    stats.ingested_failed += 1;
                }
            }

            if self.batch_should_flush(batch_upserts.len(), batch_deletes.len(), last_flush) {
                if !flush_batch(&mut batch_upserts, &mut batch_deletes, &mut pending_ok_meta)? {
                    stats.cancelled = true;
                    break;
                }
                last_flush = Instant::now();
            }
        }

        if !stats.cancelled
            && !flush_batch(&mut batch_upserts, &mut batch_deletes, &mut pending_ok_meta)?
        {
            stats.cancelled = true;
        }
        if let Some(p) = progress {
            p.clear_count();
        }
        stats.derived_text_read_errors = self.derived_text_read_errors.take();
        if stats.derived_text_read_errors > 0 {
            // A normal scan/watch may replace already-indexed derived text with an empty
            // field. Existing next-start rebuild reservation repairs that case too.
            writer.report_failure(
                "ingest derived text read",
                &"derived text could not be read",
            );
        }
        Ok(stats)
    }

    /// sub-batch 投入閾値判定 (旧 should_flush と同じセマンティクス、引数は件数のみ)。
    fn batch_should_flush(
        &self,
        upsert_count: usize,
        delete_count: usize,
        last_flush: Instant,
    ) -> bool {
        let total = upsert_count + delete_count;
        total >= BATCH_FLUSH_COUNT || (total > 0 && last_flush.elapsed() >= BATCH_FLUSH_INTERVAL)
    }

    /// 画像ファイルから IndexDoc を組み立てる。build phase は書き込みを行わない。
    fn build_doc_for_image(
        &self,
        cand: &CandidateFile,
        stats: &mut IngestStats,
    ) -> Result<IndexDoc, String> {
        let (norms, bytes_read) =
            crate::ingest_text::build_per_source_for_file_counted(&cand.abs_path);
        stats.record_metadata_read(bytes_read);
        self.build_doc(cand, Container::Fs, IndexKind::Image, norms)
    }

    /// 動画ファイルから IndexDoc を組み立てる。ファイル名 / mXD XMP /
    /// sidecar tags / FFmpeg container metadata をソース別に保持する。
    fn build_doc_for_video(
        &self,
        cand: &CandidateFile,
        stats: &mut IngestStats,
    ) -> Result<IndexDoc, String> {
        let (norms, bytes_read) =
            crate::ingest_text::build_per_source_for_file_counted(&cand.abs_path);
        stats.record_metadata_read(bytes_read);
        self.build_doc(cand, Container::Fs, IndexKind::Video, norms)
    }

    /// 音声のファイル名を用意し、共通のbuild_docで保存済み文字起こしを加える。
    /// ID3 等の埋め込みメタデータは将来スコープのため読み取らない。
    fn build_doc_for_audio(&self, cand: &CandidateFile) -> Result<IndexDoc, String> {
        let norms = crate::ingest_text::build_per_source_for_filename(&cand.abs_path);
        self.build_doc(cand, Container::Fs, IndexKind::Audio, norms)
    }

    /// PDF の Info 辞書、または EPUB のファイル名だけから IndexDoc を組み立てる。
    fn build_doc_for_pdf(&self, cand: &CandidateFile) -> Result<IndexDoc, String> {
        // EPUB 内のタイトル・著者は今回の索引対象外。変換済みであっても
        // 生成 PDF の Info 辞書を読まず、元ファイル名だけを登録する。
        if cand
            .abs_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
        {
            let norms = crate::ingest_text::build_per_source_for_filename(&cand.abs_path);
            return self.build_doc(cand, Container::Fs, IndexKind::Pdf, norms);
        }
        let name = cand
            .abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let info_text = match crate::pdf_loader::get_document_info(&cand.abs_path, None) {
            Ok(info) => info.as_search_text(),
            Err(e) => {
                crate::logger::log(format!(
                    "build_doc_for_pdf: get_document_info failed (falling back to name-only): {e}"
                ));
                String::new()
            }
        };
        let norms = crate::ingest_text::build_per_source_for_pdf(&name, &info_text);
        // PDF は container="fs" 扱い (v1)
        self.build_doc(cand, Container::Fs, IndexKind::Pdf, norms)
    }

    /// IndexDoc ビルド。説明文・文字起こしは読み、Tantivy 投入用の構造体のみ返す。
    /// SQLite 側の status=Ok 書き込みは `flush_batch` 内で Tantivy commit 成功後に行う。
    /// `norms` は move で受けて IndexDoc に埋め込む — per-file で複製は発生しない。
    fn build_doc(
        &self,
        cand: &CandidateFile,
        container: Container,
        kind: IndexKind,
        mut norms: crate::ingest_text::PerSourceText,
    ) -> Result<IndexDoc, String> {
        if matches!(
            kind,
            IndexKind::Image | IndexKind::Pdf | IndexKind::Zip | IndexKind::Folder
        ) {
            norms.ai_caption =
                self.derived_text(crate::derived_text::DerivedTextKind::Caption, &cand.key);
        }
        if matches!(kind, IndexKind::Video | IndexKind::Audio) {
            norms.transcript =
                self.derived_text(crate::derived_text::DerivedTextKind::Transcript, &cand.key);
        }
        if crate::perf::is_enabled() {
            let (stored_total_bytes, png_prompt_bytes) = norms.stored_text_byte_sizes();
            crate::perf::event(
                "index",
                "stored_text_bytes",
                Some(&cand.key),
                0,
                &[
                    (
                        "stored_total_bytes",
                        serde_json::Value::from(stored_total_bytes as u64),
                    ),
                    (
                        "png_prompt_bytes",
                        serde_json::Value::from(png_prompt_bytes as u64),
                    ),
                ],
            );
        }
        Ok(IndexDoc {
            display_path: cand.abs_path.to_string_lossy().into_owned(),
            path: cand.key.clone(),
            container,
            zip_entry: String::new(),
            favorite_id: self.favorite_id,
            kind,
            mtime: cand.mtime,
            file_size: cand.file_size,
            norms,
        })
    }
}

// -----------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fts_meta::FileStatus;
    use crate::search_index_db::normalize_path;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    fn setup() -> (TempDir, FtsMetaDb, std::sync::Arc<FtsIndex>) {
        let tmp = TempDir::new().unwrap();
        let meta = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let fts = std::sync::Arc::new(FtsIndex::open_at(&tmp.path().join("fts_index")).unwrap());
        (tmp, meta, fts)
    }

    fn make_image_file(dir: &Path, name: &str) -> CandidateFile {
        let abs = dir.join(name);
        fs::write(&abs, b"jpeg-like content").unwrap();
        let meta = abs.metadata().unwrap();
        let mtime = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        CandidateFile {
            abs_path: abs.clone(),
            key: normalize_path(&abs),
            kind: CandidateKind::Image,
            mtime,
            file_size: meta.len() as i64,
            // テストではサイドカー無し → 差分用署名は本体と同値。
            diff_mtime: mtime,
            diff_size: meta.len() as i64,
        }
    }

    #[test]
    fn apply_counts_metadata_bytes_and_candidates_once_including_sidecars_and_video() {
        let (tmp, meta, fts) = setup();
        let mut candidates = Vec::new();
        for (name, body, sidecar) in [
            ("empty.jpg", b"".as_slice(), None),
            ("plain.jpg", b"no metadata".as_slice(), None),
            ("sidecar_only.jpg", b"".as_slice(), Some("sidecar only")),
            (
                "both.jpg",
                b"no metadata".as_slice(),
                Some("sidecar and image"),
            ),
            ("video.mp4", b"not a video".as_slice(), None),
        ] {
            let mut cand = make_image_file(tmp.path(), name);
            fs::write(&cand.abs_path, body).unwrap();
            cand.file_size = body.len() as i64;
            cand.diff_size = cand.file_size;
            if name.ends_with("mp4") {
                cand.kind = CandidateKind::Video;
            }
            if let Some(text) = sidecar {
                fs::write(tmp.path().join(format!("{name}.txt")), text).unwrap();
            }
            candidates.push(cand);
        }
        let expected: u64 = candidates
            .iter()
            .map(|cand| crate::ingest_text::build_per_source_for_file_counted(&cand.abs_path).1)
            .sum();
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            fts.clone(),
        );
        let session = IngestSession::new_with_caption_db_path(
            Uuid::new_v4(),
            tmp.path().to_path_buf(),
            &meta,
            &fts,
            tmp.path().join("absent-captions.db"),
        );
        let stats = session
            .apply(
                candidates,
                vec![],
                &writer,
                &GlobalIoSemaphore::new(2),
                IoPriority::Low,
                &AtomicBool::new(false),
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 5);
        assert_eq!(stats.metadata_bytes_read, expected);
        assert!(expected > 0);
        assert_eq!(
            stats.metadata_files_read, 4,
            "empty image reads zero, sidecar-only counts, both counts once"
        );
    }

    fn save_caption(db: &CaptionDb, cand: &CandidateFile, failed: bool) {
        use crate::ai_caption_db::{CaptionResult, FileSignature, SaveRequest};
        db.save(&SaveRequest {
            rotation: crate::rotation_db::Rotation::None,
            item_path: cand.abs_path.clone(),
            signature_path: cand.abs_path.clone(),
            signature: FileSignature::from_metadata(&cand.abs_path.metadata().unwrap()).unwrap(),
            cover_ref: String::new(),
            model_id: "test-model".into(),
            prompt_version: 1,
            lang: "ja".into(),
            result: if failed {
                CaptionResult::Failed
            } else {
                CaptionResult::Ok {
                    caption: "BLUE Sky".into(),
                    text: "Visible Letters".into(),
                    keywords: vec!["Search Keyword".into()],
                }
            },
        })
        .unwrap();
    }

    #[test]
    fn caption_ingest_reads_only_ok_rows_for_images_pdf_and_epub() {
        let (tmp, meta, fts) = setup();
        let path = tmp.path().join("ai_caption.db");
        let db = CaptionDb::open_at(&path).unwrap();
        let image = make_image_file(tmp.path(), "ok.jpg");
        let mut pdf = make_image_file(tmp.path(), "ok.pdf");
        pdf.kind = CandidateKind::Pdf;
        let mut epub = make_image_file(tmp.path(), "ok.epub");
        epub.kind = CandidateKind::Pdf;
        let failed = make_image_file(tmp.path(), "failed.jpg");
        for cand in [&image, &pdf, &epub] {
            save_caption(&db, cand, false);
        }
        save_caption(&db, &failed, true);
        let session = IngestSession::new(Uuid::new_v4(), tmp.path().into(), &meta, &fts)
            .with_caption_db_path(path);
        let expected = "blue sky visible letters search keyword";
        assert_eq!(
            session
                .build_doc_for_image(&image, &mut IngestStats::default())
                .unwrap()
                .norms
                .ai_caption,
            expected
        );
        assert_eq!(
            session.build_doc_for_pdf(&epub).unwrap().norms.ai_caption,
            expected
        );
        // Exercise the shared PDF build boundary without launching PDFium.
        assert_eq!(
            session
                .build_doc(
                    &pdf,
                    Container::Fs,
                    IndexKind::Pdf,
                    crate::ingest_text::build_per_source_for_filename(&pdf.abs_path)
                )
                .unwrap()
                .norms
                .ai_caption,
            expected
        );
        assert!(
            session
                .build_doc_for_image(&failed, &mut IngestStats::default())
                .unwrap()
                .norms
                .ai_caption
                .is_empty()
        );
        assert!(
            session
                .build_doc_for_audio(&image)
                .unwrap()
                .norms
                .ai_caption
                .is_empty()
        );
        // Even if a row exists, out-of-scope video/audio kinds never read it.
        assert!(
            session
                .build_doc(&image, Container::Fs, IndexKind::Video, Default::default())
                .unwrap()
                .norms
                .ai_caption
                .is_empty()
        );
    }

    #[test]
    fn caption_ingest_reopens_absent_store_and_live_connection_sees_later_commits() {
        let (tmp, meta, fts) = setup();
        let path = tmp.path().join("ai_caption.db");
        let cand = make_image_file(tmp.path(), "image.jpg");
        let mut session = IngestSession::new(Uuid::new_v4(), tmp.path().into(), &meta, &fts)
            .with_caption_db_path(path.clone());
        assert!(session.caption_db().is_none());
        assert!(!path.exists());
        let db = CaptionDb::open_at(&path).unwrap();
        save_caption(&db, &cand, false);
        session.reopen_caption_connection();
        assert!(session.caption_db().is_some());
        assert!(
            session
                .build_doc_for_image(&cand, &mut IngestStats::default())
                .unwrap()
                .norms
                .ai_caption
                .contains("blue sky")
        );
        db.delete(&cand.key).unwrap();
        assert!(
            session
                .build_doc_for_image(&cand, &mut IngestStats::default())
                .unwrap()
                .norms
                .ai_caption
                .is_empty()
        );
        save_caption(&db, &cand, false);
        assert!(
            session
                .build_doc_for_image(&cand, &mut IngestStats::default())
                .unwrap()
                .norms
                .ai_caption
                .contains("blue sky")
        );
    }

    #[test]
    fn ingest_empty_queues_is_noop() {
        let (_tmp, meta, fts) = setup();
        let session = IngestSession::new(Uuid::new_v4(), PathBuf::from("C:/x"), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);
        let stats = session
            .apply(
                vec![],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 0);
        assert_eq!(stats.deleted, 0);
    }

    #[test]
    fn cancel_interrupts_submitted_reply_without_sqlite_publication() {
        use crate::fts_writer_dispatcher::{FtsWriterDispatcher, WriterPriority};
        let (tmp, meta, fts) = setup();
        let meta = std::sync::Arc::new(meta);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let writer = FtsWriterDispatcher::start(fts.writer().unwrap(), fts.clone());
        let (blocked, release_writer, blocker_done) =
            writer.submit_test_block(WriterPriority::Background);
        blocked.recv_timeout(Duration::from_secs(10)).unwrap();
        let (submitted, release_submitter) = writer.test_gate_next_batch();
        let cand = make_image_file(tmp.path(), "shutdown.jpg");
        let key = cand.key.clone();
        let root = tmp.path().to_path_buf();
        let worker_meta = meta.clone();
        let worker_cancel = cancel.clone();
        let worker_writer = writer.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let session = IngestSession::new(Uuid::new_v4(), root, &worker_meta, &fts);
            let stats = session
                .apply(
                    vec![cand],
                    vec![],
                    &worker_writer,
                    &GlobalIoSemaphore::new(2),
                    IoPriority::Low,
                    &worker_cancel,
                    None,
                )
                .unwrap();
            done_tx.send(stats).unwrap();
        });
        submitted.recv_timeout(Duration::from_secs(10)).unwrap();
        cancel.store(true, Ordering::SeqCst);
        release_submitter.send(()).unwrap();
        let stats = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(stats.cancelled);
        assert!(meta.get(&key).unwrap().is_none());
        release_writer.send(()).unwrap();
        blocker_done.recv_timeout(Duration::from_secs(10)).unwrap();
        worker.join().unwrap();
        writer.commit(true, WriterPriority::Background).unwrap();
        assert!(meta.get(&key).unwrap().is_none());
    }

    #[test]
    fn sqlite_failure_is_reported_and_allows_later_success() {
        let (tmp, meta, fts) = setup();
        let meta = std::sync::Arc::new(meta);
        let reporter = crate::fts_integrity::FailureReporter::new(meta.clone());
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
            fts.writer().unwrap(),
            fts.clone(),
            reporter.clone(),
        );
        let db = rusqlite::Connection::open(tmp.path().join("meta.db")).unwrap();
        db.execute_batch("CREATE TRIGGER fail_ingest BEFORE INSERT ON files BEGIN SELECT RAISE(FAIL, 'injected SQLite failure'); END;").unwrap();
        let cancel = AtomicBool::new(false);
        let session = IngestSession::new(Uuid::new_v4(), tmp.path().to_path_buf(), &meta, &fts);
        let sem = GlobalIoSemaphore::new(2);
        let failed = make_image_file(tmp.path(), "first.jpg");
        let failed_key = failed.key.clone();
        assert!(
            session
                .apply(
                    vec![failed],
                    vec![],
                    &writer,
                    &sem,
                    IoPriority::Low,
                    &cancel,
                    None
                )
                .is_err()
        );
        assert!(meta.get(&failed_key).unwrap().is_none());
        assert!(meta.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            reporter.take_notifications(),
            vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
        );
        db.execute_batch("DROP TRIGGER fail_ingest;").unwrap();
        session
            .apply(
                vec![make_image_file(tmp.path(), "second.jpg")],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert!(
            meta.tantivy_rebuild_pending().unwrap(),
            "later success is not a consistency proof"
        );
        assert!(reporter.take_notifications().is_empty());
    }

    #[test]
    fn delete_failures_can_leave_old_ok_without_document_but_never_without_pending() {
        for fail_sqlite in [false, true] {
            let (tmp, meta, fts) = setup();
            let meta = std::sync::Arc::new(meta);
            let reporter = crate::fts_integrity::FailureReporter::new(meta.clone());
            let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
                fts.writer().unwrap(),
                fts.clone(),
                reporter.clone(),
            );
            let session = IngestSession::new(Uuid::new_v4(), tmp.path().to_path_buf(), &meta, &fts);
            let cancel = AtomicBool::new(false);
            let sem = GlobalIoSemaphore::new(2);
            let file = make_image_file(tmp.path(), "old.jpg");
            let key = file.key.clone();
            session
                .apply(
                    vec![file],
                    Vec::new(),
                    &writer,
                    &sem,
                    IoPriority::Low,
                    &cancel,
                    None,
                )
                .unwrap();
            let observer = rusqlite::Connection::open(tmp.path().join("meta.db")).unwrap();
            if fail_sqlite {
                observer.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON files BEGIN SELECT RAISE(FAIL, 'injected delete failure'); END;").unwrap();
            } else {
                writer.test_set_reload_failure(true);
            }
            assert!(
                session
                    .apply(
                        Vec::new(),
                        vec![key.clone()],
                        &writer,
                        &sem,
                        IoPriority::Low,
                        &cancel,
                        None
                    )
                    .is_err()
            );
            fts.reload_reader().unwrap();
            assert!(
                fts_index::find_doc_by_path(&fts.searcher(), fts.fields(), &key)
                    .unwrap()
                    .is_none()
            );
            assert!(
                meta.get(&key).unwrap().is_some(),
                "the old Ok can survive either boundary error"
            );
            assert!(meta.tantivy_rebuild_pending().unwrap());
            assert_eq!(
                reporter.take_notifications(),
                vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
            );
            writer.test_set_reload_failure(false);
        }
    }

    #[test]
    fn reader_reload_failure_prevents_sqlite_publication() {
        let (tmp, meta, fts) = setup();
        let meta = std::sync::Arc::new(meta);
        let reporter = crate::fts_integrity::FailureReporter::new(meta.clone());
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
            fts.writer().unwrap(),
            fts.clone(),
            reporter.clone(),
        );
        let cancel = AtomicBool::new(false);
        let session = IngestSession::new(Uuid::new_v4(), tmp.path().to_path_buf(), &meta, &fts);
        let sem = GlobalIoSemaphore::new(2);
        let cand = make_image_file(tmp.path(), "reload.jpg");
        let key = cand.key.clone();
        writer.test_set_reload_failure(true);
        assert!(
            session
                .apply(
                    vec![cand],
                    vec![],
                    &writer,
                    &sem,
                    IoPriority::Low,
                    &cancel,
                    None
                )
                .is_err()
        );
        assert!(meta.get(&key).unwrap().is_none());
        assert!(meta.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            reporter.take_notifications(),
            vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
        );
        writer.test_set_reload_failure(false);
        session
            .apply(
                vec![make_image_file(tmp.path(), "recovered.jpg")],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn actual_commit_persist_failure_prevents_sqlite_ok_and_reserves_rebuild_once() {
        use std::os::windows::fs::OpenOptionsExt;

        let (tmp, meta, fts) = setup();
        let meta = std::sync::Arc::new(meta);
        let reporter = crate::fts_integrity::FailureReporter::new(meta.clone());
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
            fts.writer().unwrap(),
            fts.clone(),
            reporter.clone(),
        );
        assert!(!meta.tantivy_rebuild_pending().unwrap());
        let meta_path = tmp.path().join("fts_index/meta.json");
        let old_meta = fs::read(&meta_path).unwrap();
        // FILE_SHARE_READ | FILE_SHARE_WRITE without FILE_SHARE_DELETE. This
        // exercises the patched Tantivy commit, not a mocked Result or hook.
        let blocker = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(&meta_path)
            .unwrap();
        let cancel = AtomicBool::new(false);
        let session = IngestSession::new(Uuid::new_v4(), tmp.path().to_path_buf(), &meta, &fts);
        let sem = GlobalIoSemaphore::new(2);
        let failed = make_image_file(tmp.path(), "commit_denied.jpg");
        let failed_key = failed.key.clone();
        // Call apply once and keep the blocker throughout all four atomic
        // persist attempts. The product does not retry the whole commit/apply.
        let error = session
            .apply(
                vec![failed],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(error, tantivy::TantivyError::IoError(ref io_error)
                if matches!(io_error.raw_os_error(), Some(5 | 32 | 33))),
            "expected an actual Windows persist error: {error:?}"
        );
        assert!(meta.get(&failed_key).unwrap().is_none());
        assert_eq!(fs::read(&meta_path).unwrap(), old_meta);
        assert_eq!(
            reporter.take_notifications(),
            vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
        );
        assert_eq!(
            reporter.snapshot(),
            crate::fts_integrity::MaintenanceState::RebuildOnRestart
        );
        let observer = rusqlite::Connection::open_with_flags(
            tmp.path().join("meta.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let pending: i64 = observer
            .query_row(
                "SELECT value FROM index_state WHERE key='tantivy_rebuild_pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 1, "rebuild request must already be durable");

        drop(blocker);
        let recovered = make_image_file(tmp.path(), "later_success.jpg");
        let recovered_key = recovered.key.clone();
        let stats = session
            .apply(
                vec![recovered],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        assert_eq!(
            meta.get(&recovered_key).unwrap().unwrap().status,
            FileStatus::Ok
        );
        assert!(meta.get(&failed_key).unwrap().is_none());
        assert!(meta.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            reporter.snapshot(),
            crate::fts_integrity::MaintenanceState::RebuildOnRestart
        );
        assert!(reporter.take_notifications().is_empty());
    }

    #[test]
    fn ingest_image_marks_ok_and_searchable() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let root = tmp.path().to_path_buf();
        let session = IngestSession::new(fav, root.clone(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let cand = make_image_file(tmp.path(), "sunset_夕焼け.jpg");
        let key = cand.key.clone();
        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        assert_eq!(stats.ingested_failed, 0);

        // fts_meta 側が ok に遷移している
        let row = meta.get(&key).unwrap().unwrap();
        assert_eq!(row.status, FileStatus::Ok);
        assert_eq!(row.index_generation, 1);
        assert_eq!(row.favorite_id, fav);

        // Tantivy 側で検索できる
        fts.reload_reader().unwrap();
        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["夕焼け"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(Path::new(&hits[0].0), tmp.path().join("sunset_夕焼け.jpg"));
    }

    #[test]
    fn ingest_converted_epub_uses_filename_without_generated_pdf_metadata() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);
        let logical = tmp.path().join("sunflower_book.epub");
        fs::write(&logical, b"test epub source").unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&logical, 1, 42);
        let _info = crate::pdf_loader::pin_document_info_for_test(
            &logical,
            crate::pdf_loader::PdfDocumentInfo {
                title: Some("SecretMetadataTitle".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            crate::pdf_loader::get_document_info(&logical, None)
                .unwrap()
                .title
                .as_deref(),
            Some("SecretMetadataTitle"),
            "fixture の生成 PDF に検索可能な Info タイトルがあること",
        );
        let mut cand = make_image_file(tmp.path(), "sunflower_book.epub");
        cand.kind = CandidateKind::Pdf;
        let key = cand.key.clone();
        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        assert_eq!(stats.ingested_failed, 0);
        assert_eq!(meta.get(&key).unwrap().unwrap().status, FileStatus::Ok);
        fts.reload_reader().unwrap();
        let favs = [fav];
        let search = |word: &str| {
            let q = fts_index::build_bigram_and_query(
                fts.fields(),
                &[word],
                &crate::fts_index::QueryFilters {
                    favorite_ids: Some(&favs),
                    ..Default::default()
                },
            )
            .unwrap();
            fts_index::search_page(&fts.searcher(), fts.fields(), &q, 0, 10).unwrap()
        };
        assert_eq!(Path::new(&search("sunflower_book")[0].0), logical);
        assert!(search("SecretMetadataTitle").is_empty());
    }

    #[test]
    fn delete_purges_immediately() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let cand = make_image_file(tmp.path(), "a.jpg");
        let key = cand.key.clone();
        session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        fts.reload_reader().unwrap();
        assert!(meta.get(&key).unwrap().is_some());

        // 削除
        let stats = session
            .apply(
                vec![],
                vec![key.clone()],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.deleted, 1);
        // Tantivy commit 後に SQLite delete_paths が flush で走り、物理削除されている
        assert!(meta.get(&key).unwrap().is_none());

        // Tantivy 側からも消えている
        fts.reload_reader().unwrap();
        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["a.jpg"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        assert_eq!(hits.len(), 0);
    }

    /// タグ刷新 (f64f6b4e〜) で通常 ingest は XMP `dc:subject` の mIV `#` タグを
    /// FTS 索引へ投影しなくなった (タグは tags.db 専有。`ingest_text.rs` の `tags`
    /// フィールドは移行時のみ参照し、通常 ingest では populate しない)。
    /// よってサイドカーに `#` タグを持つ動画を ingest しても、その動画自体は Video
    /// として索引されるが、`#` タグ文字列では FTS 検索にヒットしない。
    /// この経路が再び FTS へ漏れない (= 2 索引へ投影しない設計) ことの回帰ガード。
    #[test]
    fn video_file_with_sidecar_tags_ingests_but_tag_not_in_fts() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let mut cand = make_image_file(tmp.path(), "tagged_movie.mp4");
        cand.kind = CandidateKind::Video;
        std::fs::write(
            tmp.path().join("tagged_movie.mp4.xmp"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
           xmlns:dc="http://purl.org/dc/elements/1.1/">
    <rdf:Description>
      <dc:subject>
        <rdf:Bag>
          <rdf:li>#video_ingest_marker</rdf:li>
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#,
        )
        .unwrap();
        let key = cand.key.clone();

        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        let row = meta.get(&key).unwrap().unwrap();
        assert_eq!(row.status, FileStatus::Ok);
        assert_eq!(row.kind, IndexKind::Video);

        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["video_ingest_marker"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        fts.reload_reader().unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        // タグ刷新後: `#` タグは FTS へ投影されないので 0 件 (旧挙動は 1 件)。
        // タグの検索は tags.db / タグビュー側で行う。
        assert_eq!(hits.len(), 0);
    }

    #[test]
    fn audio_file_ingests_as_audio_with_filename_only() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let mut cand = make_image_file(tmp.path(), "SearchableSong.MP3");
        cand.kind = CandidateKind::Audio;
        let key = cand.key.clone();
        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        assert_eq!(meta.get(&key).unwrap().unwrap().kind, IndexKind::Audio);

        let favs = [fav];
        let kinds = [IndexKind::Audio];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["searchablesong"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                kinds: Some(&kinds),
                target: crate::fts_index::SearchTarget::Only(vec![
                    crate::fts_index::SourceKind::Filename,
                ]),
                ..Default::default()
            },
        )
        .unwrap();
        fts.reload_reader().unwrap();
        let hits = fts_index::search_page(&fts.searcher(), fts.fields(), &q, 0, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(Path::new(&hits[0].0), tmp.path().join("SearchableSong.MP3"));
    }

    /// Codex P1 回帰: ingest commit 後に reader が確実に reload 済みであること。
    /// post-filter は同じ Tantivy snapshot から STORED 原文を引くので、commit 後に
    /// 古い snapshot を読まされると偽陽性になる。`IngestSession::apply` 完了直後に
    /// reader が最新を見えていれば OK。
    #[test]
    fn ingest_commit_implies_reader_sees_latest_commit() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let cand = make_image_file(tmp.path(), "raceguard.jpg");
        let key = cand.key.clone();
        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(stats.ingested_ok, 1);
        // status=Ok になっていることを fts_meta 側で確認
        let row = meta.get(&key).unwrap().unwrap();
        assert_eq!(row.status, FileStatus::Ok);
        // 明示 reload を呼ばずに searcher を取る → reader は既に新 commit を見えているはず
        let searcher = fts.searcher();
        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["raceguard"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        assert_eq!(
            hits.len(),
            1,
            "ingest 完了直後 (commit + reader reload 後) の searcher は新 doc を見えるべき"
        );
    }

    #[test]
    fn cancel_mid_ingest_flushes_partial_and_returns_cancelled() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(true); // 最初から cancel

        let cand = make_image_file(tmp.path(), "skip.jpg");
        let stats = session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert!(stats.cancelled);
        assert_eq!(stats.ingested_ok, 0);
    }

    #[test]
    fn re_ingest_existing_path_bumps_generation() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        let cand = make_image_file(tmp.path(), "a.jpg");
        let key = cand.key.clone();
        session
            .apply(
                vec![cand.clone()],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();

        let gen1 = meta.get(&key).unwrap().unwrap().index_generation;

        // 再 ingest (例: ファイル更新シミュレーション)
        session
            .apply(
                vec![cand],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        let gen2 = meta.get(&key).unwrap().unwrap().index_generation;
        assert!(gen2 > gen1, "generation が増える");
    }

    #[test]
    fn failed_residue_detected_by_reconciliation_hook() {
        // ingest 中に build_doc が失敗 (= mark_failed が呼ばれる) ケース。
        // list_not_ok_paths で Failed を回収できることを確認する。
        let (_tmp, meta, _fts) = setup();
        let fav = Uuid::new_v4();
        let key = "c:/never/exists.jpg".to_string();
        meta.upsert_meta_ok(
            &key,
            fav,
            std::path::Path::new("C:/"),
            IndexKind::Image,
            0,
            0,
        )
        .unwrap();
        meta.mark_failed(&key).unwrap();

        let not_ok = meta.list_not_ok_paths(fav).unwrap();
        assert_eq!(not_ok.len(), 1);
        assert_eq!(not_ok[0].0, key);
        assert_eq!(not_ok[0].1, FileStatus::Failed);
    }

    #[test]
    fn batch_flush_threshold_is_respected() {
        let (tmp, meta, fts) = setup();
        let fav = Uuid::new_v4();
        let session = IngestSession::new(fav, tmp.path().to_path_buf(), &meta, &fts);
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
        );
        let sem = GlobalIoSemaphore::new(2);
        let cancel = AtomicBool::new(false);

        // BATCH_FLUSH_COUNT を超える数を投入 (130 件 → 少なくとも 1 回は途中 flush がある)
        let mut cands = Vec::new();
        for i in 0..130 {
            cands.push(make_image_file(tmp.path(), &format!("b{:03}.jpg", i)));
        }
        let stats = session
            .apply(cands, vec![], &writer, &sem, IoPriority::Low, &cancel, None)
            .unwrap();
        assert_eq!(stats.ingested_ok, 130);
        // 全 ok になっている
        fts.reload_reader().unwrap();
        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["b000"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        assert!(!hits.is_empty());
    }
    #[test]
    fn caption_ingest_uninitialized_store_does_not_reserve_rebuild_and_reopens_after_init() {
        for sqlite_header in [false, true] {
            let (tmp, meta, fts) = setup();
            let path = tmp.path().join("ai_caption.db");
            if sqlite_header {
                let conn = rusqlite::Connection::open(&path).unwrap();
                conn.execute_batch("PRAGMA user_version = 0;").unwrap();
            } else {
                fs::write(&path, []).unwrap();
            }
            let candidate = make_image_file(tmp.path(), "initializing.jpg");
            let mut session = IngestSession::new_with_caption_db_path(
                Uuid::new_v4(),
                tmp.path().into(),
                &meta,
                &fts,
                path.clone(),
            );
            assert!(session.caption_db().is_none());
            let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
                fts.writer().unwrap(),
                std::sync::Arc::clone(&fts),
                crate::fts_integrity::FailureReporter::new(std::sync::Arc::new(
                    FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap(),
                )),
            );
            let sem = GlobalIoSemaphore::new(1);
            let cancel = AtomicBool::new(false);
            let result = session
                .apply(
                    vec![candidate.clone()],
                    vec![],
                    &writer,
                    &sem,
                    IoPriority::Low,
                    &cancel,
                    None,
                )
                .unwrap();
            assert_eq!(result.ingested_ok, 1);
            assert_eq!(result.derived_text_read_errors, 0);
            assert!(!meta.tantivy_rebuild_pending().unwrap());
            assert!(writer.test_take_failure_notifications().is_empty());

            let db = CaptionDb::open_at(&path).unwrap();
            save_caption(&db, &candidate, false);
            session.reopen_caption_connection();
            assert!(session.caption_db().is_some());
            let result = session
                .apply(
                    vec![candidate.clone()],
                    vec![],
                    &writer,
                    &sem,
                    IoPriority::Low,
                    &cancel,
                    None,
                )
                .unwrap();
            assert_eq!(result.derived_text_read_errors, 0);
            let searcher = fts.searcher();
            let address = fts_index::find_doc_by_path(&searcher, fts.fields(), &candidate.key)
                .unwrap()
                .unwrap();
            let text = fts_index::doc_per_source_text(&searcher, fts.fields(), address).unwrap();
            assert_eq!(text.ai_caption, "blue sky visible letters search keyword");
            assert!(!meta.tantivy_rebuild_pending().unwrap());
            assert!(writer.test_take_failure_notifications().is_empty());
        }
    }

    #[test]
    fn caption_ingest_read_failure_reserves_rebuild_but_absent_store_does_not() {
        let (tmp, meta, fts) = setup();
        let path = tmp.path().join("ai_caption.db");
        let candidate = make_image_file(tmp.path(), "one.jpg");
        let key = candidate.key.clone();
        let mut session = IngestSession::new_with_caption_db_path(
            Uuid::new_v4(),
            tmp.path().into(),
            &meta,
            &fts,
            path.clone(),
        );
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
            fts.writer().unwrap(),
            std::sync::Arc::clone(&fts),
            crate::fts_integrity::FailureReporter::new(std::sync::Arc::new(
                FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap(),
            )),
        );
        let sem = GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let result = session
            .apply(
                vec![candidate.clone()],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(result.derived_text_read_errors, 0);
        assert!(!meta.tantivy_rebuild_pending().unwrap());
        let db = CaptionDb::open_at(&path).unwrap();
        save_caption(&db, &candidate, false);
        session.reopen_caption_connection();
        let conn = rusqlite::Connection::open(&path).unwrap();
        // Simulate unreadable stored content which had already been acknowledged.
        conn.execute(
            "UPDATE captions SET keywords='invalid-json' WHERE item_key=?1",
            [&key],
        )
        .unwrap();
        conn.execute("UPDATE captions SET indexed=1 WHERE item_key=?1", [&key])
            .unwrap();
        let result = session
            .apply(
                vec![candidate],
                vec![],
                &writer,
                &sem,
                IoPriority::Low,
                &cancel,
                None,
            )
            .unwrap();
        assert_eq!(
            result.ingested_ok, 1,
            "ordinary metadata ingest continues without caption text"
        );
        assert_eq!(result.derived_text_read_errors, 1);
        assert!(meta.tantivy_rebuild_pending().unwrap());
        let indexed: bool = conn
            .query_row(
                "SELECT indexed FROM captions WHERE item_key=?1",
                [&key],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            indexed,
            "user-created caption state is never rewritten during read failure"
        );
        assert_eq!(
            writer.test_take_failure_notifications(),
            vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
        );
    }
}
