use super::*;

/// Decode on the quality-dialog worker. A RAW failure stays typed here and
/// cannot be retried through `image`'s TIFF reader.
fn decode_thumb_quality_sample(
    source: ThumbSampleSource,
    sample_px: u32,
    raw_executor: &crate::raw::RawDevelopExecutor,
) -> Result<Option<(image::DynamicImage, u64)>, crate::raw::RawError> {
    match source {
        ThumbSampleSource::File(path) => {
            let image = if crate::raw_format::is_raw_path(&path) {
                Some(
                    crate::thumb_loader::decode_raw_thumbnail_on_worker(
                        crate::raw::RawOwnedSource::Path(path.clone()),
                        sample_px,
                        raw_executor,
                    )?
                    .image,
                )
            } else {
                crate::image_decode::decode(
                    crate::image_decode::Source::Path(&path),
                    crate::avif_decoder::Workload::Background,
                    false,
                    None,
                )
                .ok()
                .map(|decoded| decoded.image)
            };
            Ok(image.map(|image| {
                let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                (image, size)
            }))
        }
        ThumbSampleSource::ZipEntry {
            zip_path,
            entry_name,
        } => {
            let bytes = match crate::zip_loader::read_entry_bytes(&zip_path, &entry_name) {
                Ok(bytes) => bytes,
                Err(_) => return Ok(None),
            };
            let size = bytes.len() as u64;
            let image = if crate::raw_format::is_raw_path(Path::new(&entry_name)) {
                Some(
                    crate::thumb_loader::decode_raw_thumbnail_on_worker(
                        crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)),
                        sample_px,
                        raw_executor,
                    )?
                    .image,
                )
            } else {
                crate::image_decode::decode(
                    crate::image_decode::Source::Bytes {
                        bytes: &bytes,
                        hint: &entry_name,
                    },
                    crate::avif_decoder::Workload::Background,
                    false,
                    None,
                )
                .ok()
                .map(|decoded| decoded.image)
            };
            Ok(image.map(|image| (image, size)))
        }
    }
}

/// Shared worker boundary for both ZIP batch modes. JPEG DCT retains its
/// original source dimensions; other decoders carry their orientation explicitly.
fn decode_cache_zip_image(
    bytes: &[u8],
    entry_name: &str,
    turbo: Option<(image::DynamicImage, ScaleStats)>,
    cancel: &Arc<AtomicBool>,
) -> Option<(image::DynamicImage, Option<(u32, u32)>)> {
    decode_cache_zip_image_with_orientation_reader(
        bytes,
        entry_name,
        turbo,
        cancel,
        read_exif_orientation_from_bytes,
    )
}

fn decode_cache_zip_image_with_orientation_reader(
    bytes: &[u8],
    entry_name: &str,
    turbo: Option<(image::DynamicImage, ScaleStats)>,
    cancel: &Arc<AtomicBool>,
    read_orientation: impl FnOnce(&[u8]) -> u16,
) -> Option<(image::DynamicImage, Option<(u32, u32)>)> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let (decoded, dct_stats) = match turbo {
        Some((image, stats)) => (
            crate::image_decode::Decoded::legacy(image, crate::stats::DecodeSource::Native),
            Some(stats),
        ),
        None => (
            crate::image_decode::decode(
                crate::image_decode::Source::Bytes {
                    bytes,
                    hint: entry_name,
                },
                crate::avif_decoder::Workload::Background,
                false,
                Some(cancel),
            )
            .ok()?,
            None,
        ),
    };
    if decoded.orientation == crate::image_decode::Orientation::Applied {
        let dims = (decoded.image.width(), decoded.image.height());
        return Some((decoded.image, Some(dims)));
    }
    // Parse once, and use the same value for pixels and the DCT source size.
    let orientation = read_orientation(bytes);
    Some((
        apply_orientation(decoded.image, orientation),
        dct_stats.map(|stats| stats.source_dims_after_exif(orientation)),
    ))
}

#[inline]
fn batch_pdf_parent_present(
    cache_map: &std::collections::HashMap<String, crate::catalog::CacheEntry>,
    key: &str,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    mtime: i64,
    file_size: i64,
) -> bool {
    if epub_read.is_some() {
        cache_map
            .get(key)
            .is_some_and(|entry| entry.mtime == mtime && entry.file_size == file_size)
    } else {
        cache_map.contains_key(key)
    }
}

#[cfg(test)]
mod epub_stamp_tests {
    use super::*;

    #[test]
    fn epub_batch_parent_row_requires_generation_while_pdf_keeps_presence_check() {
        let key = "book.epub".to_string();
        let map = std::collections::HashMap::from([(
            key.clone(),
            crate::catalog::CacheEntry {
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                mtime: 17,
                file_size: 4096,
                jpeg_data: Vec::new(),
                cover: crate::cover_identity::CoverIdentity::Legacy,
                source_dims: None,
                layout_dims: None,
                folder_provenance: None,
                selection_proof: None,
            },
        )]);
        let first = crate::pdf_loader::generation_target_for_test(Path::new("book.epub"), 17, 4096);
        let second =
            crate::pdf_loader::generation_target_for_test(Path::new("book.epub"), 18, 4096);
        assert!(batch_pdf_parent_present(&map, &key, Some(&first), 17, 4096));
        assert!(!batch_pdf_parent_present(
            &map,
            &key,
            Some(&second),
            18,
            4096
        ));
        assert!(batch_pdf_parent_present(&map, &key, None, 18, 4096));
    }
}

impl App {
    // -------------------------------------------------------------------
    // サムネイル画質設定ダイアログ (A/B 比較)
    // -------------------------------------------------------------------
    pub(crate) fn open_thumb_quality_dialog(&mut self, _ctx: &egui::Context) {
        // 既存状態をリセット
        self.tq.sample = None;
        self.tq.sample_display_name = None;
        self.tq.sample_original_size = 0;
        self.tq.load_failed = false;
        self.tq.a_texture = None;
        self.tq.b_texture = None;
        self.tq.a_bytes = 0;
        self.tq.b_bytes = 0;
        self.tq.load_pending = None;

        // A/B スライダー初期値はダイアログを開いた瞬間に確定しておく
        // (decode 待ち中にユーザがスライダーを触っても同期的に反映できるように)
        self.tq.a_size = self.settings.thumb_px;
        self.tq.a_quality = self.settings.thumb_quality;
        self.tq.b_size = self.settings.thumb_px;
        self.tq.b_quality = (self.settings.thumb_quality as u32 + 10).min(95) as u8;

        // 最後に選択した有効な画像サンプルを取得
        self.update_last_selected_image();
        let Some(source) = self.last_selected_thumb_sample.clone() else {
            // None のままダイアログを開く (メッセージだけ出る)
            self.tq.show = true;
            return;
        };

        // decode を worker に回す。20MP 超や巨大 RAW の image::open、ZIP entry 読込は UI を
        // 数百ms〜秒単位止めるため同期実行しない。ダイアログは即座に「読み込み中」で開く。
        let (tx, rx) = mpsc::channel();
        let display_name = source.display_name();
        let raw_executor = Arc::clone(&self.raw_develop_executor);
        let sample_px = self.settings.thumb_px;
        std::thread::Builder::new()
            .name("thumb-quality-sample-decode".into())
            .spawn(move || {
                let result = match decode_thumb_quality_sample(source, sample_px, &raw_executor) {
                    Ok(result) => result,
                    Err(error) => {
                        crate::logger::log(format!("RAW quality sample decode failed: {error}"));
                        None
                    }
                };
                let _ = tx.send(result);
            })
            .ok();
        self.tq.load_pending = Some(ThumbQualityLoadPending { display_name, rx });
        self.tq.show = true;
    }

    /// worker からの decode 結果を拾い、サンプル確定時に A/B プレビューを初期生成する。
    pub(crate) fn poll_thumb_quality_pending(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.tq.load_pending.as_ref() else {
            return;
        };
        let msg = match pending.rx.try_recv() {
            Ok(m) => m,
            Err(mpsc::TryRecvError::Empty) => {
                if self.tq.show {
                    // decode 待ちの間はプログレス表示更新のために再描画要求
                    ctx.request_repaint();
                }
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.tq.load_pending = None;
                self.tq.load_failed = true;
                return;
            }
        };
        let display_name = pending.display_name.clone();
        self.tq.load_pending = None;
        let Some((img, orig_size)) = msg else {
            self.tq.load_failed = true;
            return;
        };
        self.tq.sample = Some(Arc::new(img));
        self.tq.sample_display_name = Some(display_name);
        self.tq.sample_original_size = orig_size;
        self.reencode_tq_panel(true);
        self.reencode_tq_panel(false);
    }

    /// A/B プレビューの再エンコードを worker に依頼する。
    /// `encode_thumb_webp` + resize + webp + `decode_thumb_to_color_image` は 20MP 級で
    /// 合計 100-300ms かかる。スライダー操作で連射される場合、前回 pending は cancel して
    /// 最新だけ texture に反映する。
    pub(crate) fn reencode_tq_panel(&mut self, is_a: bool) {
        let Some(sample) = self.tq.sample.clone() else {
            return;
        };
        let (size, quality) = if is_a {
            (self.tq.a_size, self.tq.a_quality)
        } else {
            (self.tq.b_size, self.tq.b_quality)
        };

        // 前回の encode pending は cancel。まだ走っていれば send 前に早期 return してくれる。
        if let Some(prev) = if is_a {
            self.tq.a_encode_pending.as_ref()
        } else {
            self.tq.b_encode_pending.as_ref()
        } {
            prev.cancel.store(true, Ordering::Relaxed);
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let cancel_worker = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("thumb-quality-encode".into())
            .spawn(move || {
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let encoded = crate::catalog::encode_thumb_webp(&sample, size, quality as f32);
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let result = encoded.and_then(|(data, _w, _h)| {
                    let bytes = data.len();
                    crate::catalog::decode_thumb_to_color_image(&data)
                        .map(|color_image| TqEncodeResult { bytes, color_image })
                });
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(result);
            })
            .ok();

        let pending = TqEncodePending { cancel, rx };
        if is_a {
            self.tq.a_encode_pending = Some(pending);
        } else {
            self.tq.b_encode_pending = Some(pending);
        }
    }

    /// A/B encode worker の完了を拾う。`load_texture` だけ UI スレッドで実行する。
    /// 未完了の pending が残っている間は再描画要求する。
    pub(crate) fn poll_tq_encode_pending(&mut self, ctx: &egui::Context) {
        // A 側
        let mut a_repaint_needed = false;
        if let Some(pending) = self.tq.a_encode_pending.as_ref() {
            match pending.rx.try_recv() {
                Ok(Some(result)) => {
                    let tex = ctx.load_texture(
                        "tq_preview_a",
                        result.color_image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.tq.a_bytes = result.bytes;
                    self.tq.a_texture = Some(tex);
                    self.tq.a_encode_pending = None;
                }
                Ok(None) => {
                    // encode 失敗。旧テクスチャは残す (0 にリセットだけ)。
                    self.tq.a_bytes = 0;
                    self.tq.a_encode_pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    a_repaint_needed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.tq.a_encode_pending = None;
                }
            }
        }
        // B 側
        let mut b_repaint_needed = false;
        if let Some(pending) = self.tq.b_encode_pending.as_ref() {
            match pending.rx.try_recv() {
                Ok(Some(result)) => {
                    let tex = ctx.load_texture(
                        "tq_preview_b",
                        result.color_image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.tq.b_bytes = result.bytes;
                    self.tq.b_texture = Some(tex);
                    self.tq.b_encode_pending = None;
                }
                Ok(None) => {
                    self.tq.b_bytes = 0;
                    self.tq.b_encode_pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    b_repaint_needed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.tq.b_encode_pending = None;
                }
            }
        }
        if a_repaint_needed || b_repaint_needed {
            ctx.request_repaint();
        }
    }

    pub(crate) fn close_thumb_quality_dialog(&mut self) {
        self.tq.show = false;
        self.tq.sample = None;
        self.tq.sample_display_name = None;
        self.tq.load_failed = false;
        self.tq.a_texture = None;
        self.tq.b_texture = None;
        self.tq.fullscreen = false;
        self.tq.load_pending = None;
        // encode worker 停止要求。pending 構造体が drop されると tx も落ちるので追加送信は無視される。
        if let Some(p) = self.tq.a_encode_pending.as_ref() {
            p.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(p) = self.tq.b_encode_pending.as_ref() {
            p.cancel.store(true, Ordering::Relaxed);
        }
        self.tq.a_encode_pending = None;
        self.tq.b_encode_pending = None;
    }

    // -------------------------------------------------------------------
    // キャッシュ作成（バックグラウンドで選択フォルダ以下を再帰処理）
    // -------------------------------------------------------------------
    pub(crate) fn start_cache_creation(&mut self) {
        if self.cc.worker_active.load(Ordering::Acquire) {
            return;
        }
        // 選択されたお気に入りを集める（名前とパスのペア）
        let targets: Vec<(String, PathBuf)> = self
            .settings
            .favorites
            .iter()
            .zip(self.cc.checked.iter())
            .filter_map(|(f, &c)| {
                if c {
                    Some((f.name.clone(), f.path.clone()))
                } else {
                    None
                }
            })
            .collect();

        if targets.is_empty() {
            return;
        }

        // 状態リセット
        let hold = self.idle_prepare.owner.hold();
        self.cc.running = true;
        self.cc.counting.store(true, Ordering::Relaxed);
        self.cc.total.store(0, Ordering::Relaxed);
        self.cc.done.store(0, Ordering::Relaxed);
        self.cc.finished.store(false, Ordering::Relaxed);
        self.cc.result = None;
        *self.cc.current.lock().unwrap() = String::new();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cc.cancel = Arc::clone(&cancel);

        // ベースラインは worker 側で取得する。`cache_stats` は read_dir + metadata の全走査で
        // キャッシュフォルダが大きいと UI スレッドで数百 ms ブロックしうるため、開始ボタン直後は
        // 0 のまま返して worker 内で書き換える (docs/ui-responsiveness.md §4 チェックリスト)。
        self.cc.cache_size.store(0, Ordering::Relaxed);

        // atomic クローン
        let counting = Arc::clone(&self.cc.counting);
        let total = Arc::clone(&self.cc.total);
        let done = Arc::clone(&self.cc.done);
        let size_atomic = Arc::clone(&self.cc.cache_size);
        let current = Arc::clone(&self.cc.current);
        let thumb_px = self.settings.thumb_px;
        let thumb_quality = self.settings.thumb_quality;
        let raw_executor = Arc::clone(&self.raw_develop_executor);
        let threads = self.settings.parallelism.thread_count();
        let batch_zip = self.settings.batch_cache_zip_contents;
        let batch_pdf = self.settings.batch_cache_pdf_contents;
        let books_root = self.settings.book_root.clone();

        let catalog_work = crate::catalog::CatalogWork::default();
        let build = move || {
            // baseline: worker 冒頭で取得 (UI スレッドブロッキング回避)
            let cache_dir = crate::catalog::default_cache_dir();
            let (_, baseline) = crate::catalog::cache_stats(&cache_dir);
            size_atomic.store(baseline, Ordering::Relaxed);

            // Pass 1: カウント
            let mut all_folders: Vec<PathBuf> = Vec::new();
            for (_, path) in &targets {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                walk_dirs_recursive(path, &mut all_folders, &cancel);
            }
            total.store(all_folders.len(), Ordering::Relaxed);
            counting.store(false, Ordering::Relaxed);

            if cancel.load(Ordering::Relaxed) {
                return;
            }

            // 処理用 rayon プール
            let pool = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
                Ok(p) => p,
                Err(_) => {
                    return;
                }
            };

            // Pass 2: フォルダを順次処理、内部画像は並列デコード
            for folder in &all_folders {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }

                // お気に入り名 > 相対パス の形式で表示用文字列を生成
                let folder_display = targets
                    .iter()
                    .find(|(_, base)| folder.starts_with(base))
                    .map(|(name, base)| match folder.strip_prefix(base) {
                        Ok(rel) if rel.as_os_str().is_empty() => name.clone(),
                        Ok(rel) => format!("{} > {}", name, rel.to_string_lossy()),
                        Err(_) => folder.to_string_lossy().to_string(),
                    })
                    .unwrap_or_else(|| folder.to_string_lossy().to_string());
                *current.lock().unwrap() = folder_display.clone();

                // ファイル列挙（単一フォルダ、再帰なし — 画像・ZIP・PDF を1パスで分類）
                let mut images: Vec<(PathBuf, i64, i64)> = Vec::new();
                let mut zip_files: Vec<(PathBuf, i64, i64)> = Vec::new();
                let mut pdf_files: Vec<(PathBuf, i64, i64)> = Vec::new();
                if let Ok(entries) = std::fs::read_dir(folder) {
                    for entry in entries.flatten() {
                        // entry.file_type() は FindFirstFile/FindNextFile の戻りを再利用するので
                        // per-entry GetFileAttributes syscall を避けられる
                        // (docs/ui-responsiveness.md §4)。キャッシュ作成の大量フォルダ走査で効く。
                        let Ok(ft) = entry.file_type() else {
                            continue;
                        };
                        if !ft.is_file() {
                            continue;
                        }
                        let p = entry.path();
                        if is_apple_double(&p) {
                            continue;
                        }
                        let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
                            continue;
                        };
                        let ext_lower = ext.to_ascii_lowercase();
                        let meta = || {
                            let m = entry.metadata().ok()?;
                            let mtime = crate::ui_helpers::mtime_secs(&m);
                            let file_size = m.len() as i64;
                            Some((mtime, file_size))
                        };
                        if crate::folder_tree::is_recognized_image_ext(&ext_lower) {
                            if let Some((mt, fs)) = meta() {
                                images.push((p, mt, fs));
                            }
                        } else if crate::folder_tree::is_zip_extension(&ext_lower) {
                            if let Some((mt, fs)) = meta() {
                                zip_files.push((p, mt, fs));
                            }
                        } else if crate::folder_tree::is_paged_document_path(&p)
                            && let Some((mt, fs)) = meta()
                        {
                            pdf_files.push((p, mt, fs));
                        }
                    }
                }

                if images.is_empty() && zip_files.is_empty() && pdf_files.is_empty() {
                    done.fetch_add(1, Ordering::Relaxed);
                    continue;
                }

                // カタログを開く（1フォルダ1DB）
                let Ok(catalog) = catalog_work.open(folder) else {
                    done.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                let cache_map = catalog.load_all().unwrap_or_default();

                // ── 画像を並列でデコード + 保存 ──
                if !images.is_empty() {
                    pool.install(|| {
                        use rayon::prelude::*;
                        images.par_iter().for_each(|(path, mtime, file_size)| {
                            if cancel.load(Ordering::Relaxed) {
                                return;
                            }
                            let filename = match path.file_name().and_then(|n| n.to_str()) {
                                Some(n) => n,
                                None => return,
                            };
                            if let Some(entry) = cache_map.get(filename) {
                                if entry.mtime == *mtime && entry.file_size == *file_size {
                                    return;
                                }
                            }
                            if let Some(bytes) = build_and_save_one(
                                path,
                                &catalog,
                                *mtime,
                                *file_size,
                                thumb_px,
                                thumb_quality,
                                &raw_executor,
                                books_root.as_deref(),
                            ) {
                                size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                            }
                        });
                    });
                }

                // ── ZIP ファイルの中身をキャッシュ ──
                for (zip_path, zip_mtime, zip_file_size) in &zip_files {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let zip_fname = match zip_path.file_name().and_then(|n| n.to_str()) {
                        Some(n) => n.to_string(),
                        None => continue,
                    };
                    let folder_key = format!("{}{}", CACHE_KEY_ZIP, zip_fname);

                    if batch_zip {
                        *current.lock().unwrap() = format!("{} > {}", folder_display, zip_fname);
                        let entries = match crate::zip_loader::enumerate_image_entries(zip_path) {
                            Ok(e) => e,
                            Err(_) => continue,
                        };
                        let zip_catalog = match catalog_work.open(zip_path) {
                            Ok(c) => c,
                            Err(_) => continue,
                        };
                        let zip_cache_map = zip_catalog.load_all().unwrap_or_default();
                        let entry_count = entries.len();

                        // 先頭エントリの WebP を並列処理中にキャプチャ。
                        // DCT scale で縮小済みの場合に親フォルダ catalog でも
                        // **元寸法**を保存するため、source_dims override も同梱する。
                        let first_webp: Arc<
                            Mutex<Option<(image::DynamicImage, Option<(u32, u32)>, String)>>,
                        > = Arc::new(Mutex::new(None));

                        pool.install(|| {
                            use rayon::prelude::*;
                            entries.par_iter().enumerate().for_each(|(i, entry)| {
                                if cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                *current.lock().unwrap() = format!(
                                    "{} > {} ({}/{})",
                                    folder_display,
                                    zip_fname,
                                    i + 1,
                                    entry_count
                                );
                                if let Some(existing) = zip_cache_map.get(&entry.entry_name) {
                                    if existing.mtime == entry.mtime
                                        && existing.file_size == entry.uncompressed_size as i64
                                    {
                                        return;
                                    }
                                }
                                let cover = crate::thumb_loader::cover_identity_for_location(
                                    &crate::thumb_loader::ReadLocation::ArchiveEntry {
                                        archive: zip_path.clone(),
                                        entry: entry.entry_name.clone(),
                                    },
                                    None,
                                );
                                let raw = match crate::zip_loader::read_entry_bytes(
                                    zip_path,
                                    &entry.entry_name,
                                ) {
                                    Ok(b) => b,
                                    Err(_) => return,
                                };
                                if crate::raw_format::is_raw_path(Path::new(&entry.entry_name)) {
                                    let Ok(raster) = crate::thumb_loader::decode_raw_thumbnail_on_worker(
                                        crate::raw::RawOwnedSource::Bytes(Arc::from(raw)),
                                        thumb_px,
                                        &raw_executor,
                                    ) else { return };
                                    let source_dims = Some(raster.developed_dims);
                                    if i == 0 {
                                        *first_webp.lock().unwrap() = Some((
                                            raster.image.clone(), source_dims, entry.entry_name.clone(),
                                        ));
                                    }
                                    if let Some(bytes) = encode_and_save_with_source_dims(
                                        &raster.image, source_dims, &entry.entry_name,
                                        &zip_catalog, entry.mtime, entry.uncompressed_size as i64,
                                        thumb_px, thumb_quality, &cover,
                                    ) {
                                        size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                    }
                                    return;
                                }
                                // JPEG なら TurboJPEG DCT scale を試す
                                let turbo = if is_jpeg_entry(&entry.entry_name) {
                                    match decode_jpeg_turbo_scaled_from_bytes(&raw, thumb_px) {
                                        Ok(decoded) => Some(decoded),
                                        Err(DctDecodeError::TerminalRejection(msg)) => {
                                            crate::logger::log(format!(
                                                "cache_creator DCT terminal rejection ZIP {}/{}: {msg}",
                                                zip_fname, entry.entry_name
                                            ));
                                            return;
                                        }
                                        Err(DctDecodeError::Fallback(_)) => None,
                                    }
                                } else {
                                    None
                                };
                                let Some((img, source_dims)) = decode_cache_zip_image(
                                    &raw, &entry.entry_name, turbo, &cancel,
                                ) else { return };
                                // 先頭エントリをキャプチャ（親フォルダ用サムネイル再利用）。
                                // source_dims も一緒にキャプチャして parent thumb save で再利用。
                                if i == 0 {
                                    *first_webp.lock().unwrap() = Some((
                                        img.clone(),
                                        source_dims,
                                        entry.entry_name.clone(),
                                    ));
                                }
                                if let Some(bytes) = encode_and_save_with_source_dims(
                                    &img,
                                    source_dims,
                                    &entry.entry_name,
                                    &zip_catalog,
                                    entry.mtime,
                                    entry.uncompressed_size as i64,
                                    thumb_px,
                                    thumb_quality,
                                    &cover,
                                ) {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            });
                        });

                        // 先頭1枚を親フォルダの DB にも保存（フォルダ一覧用サムネイル）
                        if !cache_map.contains_key(&folder_key) {
                            let captured = first_webp.lock().unwrap().take();
                            if let Some((img, source_dims, entry_name)) = captured {
                                let cover = crate::thumb_loader::cover_identity_for_location(
                                    &crate::thumb_loader::ReadLocation::ArchiveEntry {
                                        archive: zip_path.clone(),
                                        entry: entry_name,
                                    },
                                    None,
                                );
                                if let Some(bytes) = encode_and_save_with_source_dims(
                                    &img,
                                    source_dims,
                                    &folder_key,
                                    &catalog,
                                    *zip_mtime,
                                    *zip_file_size,
                                    thumb_px,
                                    thumb_quality,
                                    &cover,
                                ) {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            }
                        }
                    } else {
                        // 先頭1枚のみ（フォルダ一覧用サムネイル）
                        if cache_map.contains_key(&folder_key) {
                            continue;
                        }
                        if let Some(first_entry) =
                            crate::zip_loader::first_image_entry(zip_path, None)
                        {
                            let cover = crate::thumb_loader::cover_identity_for_location(
                                &crate::thumb_loader::ReadLocation::ArchiveEntry {
                                    archive: zip_path.clone(),
                                    entry: first_entry.clone(),
                                },
                                None,
                            );
                            if let Ok(raw) =
                                crate::zip_loader::read_entry_bytes(zip_path, &first_entry)
                            {
                                if crate::raw_format::is_raw_path(Path::new(&first_entry)) {
                                    if let Ok(raster) =
                                        crate::thumb_loader::decode_raw_thumbnail_on_worker(
                                            crate::raw::RawOwnedSource::Bytes(Arc::from(raw)),
                                            thumb_px,
                                            &raw_executor,
                                        )
                                    {
                                        if let Some(bytes) = encode_and_save_with_source_dims(
                                            &raster.image,
                                            Some(raster.developed_dims),
                                            &folder_key,
                                            &catalog,
                                            *zip_mtime,
                                            *zip_file_size,
                                            thumb_px,
                                            thumb_quality,
                                            &cover,
                                        ) {
                                            size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                        }
                                    }
                                    continue;
                                }
                                // JPEG なら DCT scale。向きと元寸法は共通helperで確定。
                                let turbo = if is_jpeg_entry(&first_entry) {
                                    match decode_jpeg_turbo_scaled_from_bytes(&raw, thumb_px) {
                                        Ok(decoded) => Some(decoded),
                                        Err(DctDecodeError::TerminalRejection(msg)) => {
                                            crate::logger::log(format!(
                                                "cache_creator first-only DCT terminal rejection {zip_path:?}/{first_entry}: {msg}"
                                            ));
                                            continue;
                                        }
                                        Err(DctDecodeError::Fallback(_)) => None,
                                    }
                                } else {
                                    None
                                };
                                let Some((img, source_dims)) =
                                    decode_cache_zip_image(&raw, &first_entry, turbo, &cancel)
                                else {
                                    continue;
                                };
                                if let Some(bytes) = encode_and_save_with_source_dims(
                                    &img,
                                    source_dims,
                                    &folder_key,
                                    &catalog,
                                    *zip_mtime,
                                    *zip_file_size,
                                    thumb_px,
                                    thumb_quality,
                                    &cover,
                                ) {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                }

                // ── PDF ファイルの中身をキャッシュ ──
                if !pdf_files.is_empty() && !cancel.load(Ordering::Relaxed) {
                    let pw_store = crate::pdf_passwords::PdfPasswordStore::load();

                    for (pdf_path, pdf_mtime, pdf_file_size) in &pdf_files {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let epub_read = if pdf_path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
                        {
                            match crate::pdf_loader::resolve_read_target(pdf_path) {
                                Ok(read) => Some(read),
                                Err(_) => continue,
                            }
                        } else {
                            None
                        };
                        let (resolved_mtime, resolved_size) = if let Some(read) = epub_read.as_ref()
                        {
                            let Some(stamp) = read.stamp.generation_catalog_pair() else {
                                continue;
                            };
                            stamp
                        } else {
                            (*pdf_mtime, *pdf_file_size)
                        };
                        let (pdf_mtime, pdf_file_size) = (&resolved_mtime, &resolved_size);
                        let pdf_fname = match pdf_path.file_name().and_then(|n| n.to_str()) {
                            Some(n) => n.to_string(),
                            None => continue,
                        };
                        *current.lock().unwrap() = format!("{} > {}", folder_display, pdf_fname);
                        let password = pw_store.get(pdf_path);
                        let pw_ref = password.as_deref();
                        let folder_key = format!("{}{}", CACHE_KEY_PDF, pdf_fname);
                        let cover = crate::thumb_loader::cover_identity_for_location(
                            &crate::thumb_loader::ReadLocation::PdfPage {
                                pdf: pdf_path.clone(),
                                page: 0,
                            },
                            None,
                        );

                        if batch_pdf {
                            // enumerate_pages がパスワード不正時に Err を返すので
                            // 事前のパスワード判定は不要
                            let pages = match if let Some(read) = epub_read.as_ref() {
                                crate::pdf_loader::enumerate_pages_with_read_target(
                                    pdf_path,
                                    read,
                                    pw_ref,
                                    None,
                                    crate::pdf_loader::EnumerateOptions::default(),
                                )
                                .map(|result| result.pages)
                            } else {
                                crate::pdf_loader::enumerate_pages(pdf_path, pw_ref)
                            } {
                                Ok(p) => p,
                                Err(_) => continue,
                            };
                            let pdf_catalog = match catalog_work.open(pdf_path) {
                                Ok(c) => c,
                                Err(_) => continue,
                            };
                            let pdf_cache_map = pdf_catalog.load_all().unwrap_or_default();
                            let page_count = pages.len();

                            // PDF メタキャッシュ (v1.0.0) に確定 page_count を書き込む
                            // (Codex P3 対応: バッチキャッシュ生成経路でも pdf_meta を
                            // 投入することで、その後の Enter で instant ヒットさせる)。
                            if let Some(filename) = pdf_path.file_name().and_then(|n| n.to_str()) {
                                // `pw_store.get(pdf_path)` が `password.is_some()` ==
                                // 「この PDF 固有の保存パスワードがある」と等価。session 経由
                                // ではないので true/false 判定がそのまま信頼できる。
                                let password_required = password.is_some();
                                if let Err(e) = catalog.set_pdf_meta(
                                    filename,
                                    *pdf_mtime,
                                    *pdf_file_size,
                                    page_count as u32,
                                    password_required,
                                ) {
                                    crate::logger::log(format!(
                                        "  cache creator: set_pdf_meta failed for {filename}: {e}"
                                    ));
                                }
                            }

                            // PDFium ワーカーはシングルスレッド → 順次処理
                            for i in 0..page_count {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let page_num = i as u32;
                                *current.lock().unwrap() = format!(
                                    "{} > {} ({}/{})",
                                    folder_display,
                                    pdf_fname,
                                    i + 1,
                                    page_count
                                );
                                let key = crate::grid_item::pdf_page_cache_key(page_num);
                                if let Some(existing) = pdf_cache_map.get(&key) {
                                    if existing.mtime == *pdf_mtime
                                        && existing.file_size == *pdf_file_size
                                    {
                                        continue;
                                    }
                                }
                                if let Some(bytes) = crate::thumb_loader::build_and_save_one_pdf(
                                    pdf_path,
                                    epub_read.as_ref(),
                                    page_num,
                                    pw_ref,
                                    &pdf_catalog,
                                    *pdf_mtime,
                                    *pdf_file_size,
                                    thumb_px,
                                    thumb_quality,
                                ) {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            }

                            // 先頭1ページを親フォルダの DB にも保存
                            let parent_present = batch_pdf_parent_present(
                                &cache_map,
                                &folder_key,
                                epub_read.as_ref(),
                                *pdf_mtime,
                                *pdf_file_size,
                            );
                            if page_count > 0 && !parent_present {
                                // bulk cache creator は background なので Unscoped
                                // + AbortOnCancel (cancel = ユーザ明示中断意図)
                                let rendered = if let Some(read) = epub_read.as_ref() {
                                    crate::pdf_loader::render_page_with_read_target(
                                        pdf_path,
                                        read,
                                        0,
                                        thumb_px,
                                        pw_ref,
                                        None,
                                        crate::pdf_loader::JobPriority::Normal,
                                        crate::pdf_loader::PdfRenderValidity::Unscoped,
                                        crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                                    )
                                } else {
                                    crate::pdf_loader::render_page(
                                        pdf_path,
                                        0,
                                        thumb_px,
                                        pw_ref,
                                        None,
                                        crate::pdf_loader::JobPriority::Normal,
                                        crate::pdf_loader::PdfRenderValidity::Unscoped,
                                        crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                                    )
                                };
                                if let Ok(res) = rendered
                                    && let Some(bytes) = encode_and_save_with_source_dims(
                                        &res.image,
                                        res.page_size_points.catalog_layout_dims(),
                                        &folder_key,
                                        &catalog,
                                        *pdf_mtime,
                                        *pdf_file_size,
                                        thumb_px,
                                        thumb_quality,
                                        &cover,
                                    )
                                {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            }
                        } else {
                            // 先頭1ページのみ（フォルダ一覧用サムネイル）
                            //
                            // **早期 continue より先に pdf_meta を補完**する (Codex P3
                            // follow-up 対応): 既存ユーザーで thumb は既にキャッシュ済み
                            // だが pdf_meta が未投入の PDF が存在する。`continue` で
                            // 飛ばすと pdf_meta が永遠に埋まらず、Enter→placeholder の
                            // 即時化が効かない穴になる。enumerate_pages を 1 回呼んで
                            // page_count を取り pdf_meta を埋めるだけ (中身の render は
                            // 不要なのでサムネ再生成は引き続き skip)。
                            if let Some(filename) = pdf_path.file_name().and_then(|n| n.to_str()) {
                                let meta_missing = catalog
                                    .get_pdf_meta(filename, *pdf_mtime, *pdf_file_size)
                                    .ok()
                                    .flatten()
                                    .is_none();
                                if meta_missing {
                                    if let Ok(pages) = if let Some(read) = epub_read.as_ref() {
                                        crate::pdf_loader::enumerate_pages_with_read_target(
                                            pdf_path,
                                            read,
                                            pw_ref,
                                            None,
                                            crate::pdf_loader::EnumerateOptions::default(),
                                        )
                                        .map(|result| result.pages)
                                    } else {
                                        crate::pdf_loader::enumerate_pages(pdf_path, pw_ref)
                                    } {
                                        let password_required = password.is_some();
                                        if let Err(e) = catalog.set_pdf_meta(
                                            filename,
                                            *pdf_mtime,
                                            *pdf_file_size,
                                            pages.len() as u32,
                                            password_required,
                                        ) {
                                            crate::logger::log(format!(
                                                "  cache creator (catch-up): set_pdf_meta failed for {filename}: {e}"
                                            ));
                                        }
                                    }
                                }
                            }
                            if batch_pdf_parent_present(
                                &cache_map,
                                &folder_key,
                                epub_read.as_ref(),
                                *pdf_mtime,
                                *pdf_file_size,
                            ) {
                                continue;
                            }
                            // render_page がパスワード不正時に Err を返すのでそのままスキップ
                            // bulk cache creator は background なので Unscoped + AbortOnCancel
                            if let Ok(res) = if let Some(read) = epub_read.as_ref() {
                                crate::pdf_loader::render_page_with_read_target(
                                    pdf_path,
                                    read,
                                    0,
                                    thumb_px,
                                    pw_ref,
                                    None,
                                    crate::pdf_loader::JobPriority::Normal,
                                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                                )
                            } else {
                                crate::pdf_loader::render_page(
                                    pdf_path,
                                    0,
                                    thumb_px,
                                    pw_ref,
                                    None,
                                    crate::pdf_loader::JobPriority::Normal,
                                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                                )
                            } {
                                // PDF メタキャッシュにも page_count を投入する
                                // (Codex P3 対応)。`password_required` は確信できる場合
                                // (= この PDF 固有の保存パスワードあり) のみ true。
                                if let Some(filename) =
                                    pdf_path.file_name().and_then(|n| n.to_str())
                                {
                                    let password_required = password.is_some();
                                    if let Err(e) = catalog.set_pdf_meta(
                                        filename,
                                        *pdf_mtime,
                                        *pdf_file_size,
                                        res.page_count,
                                        password_required,
                                    ) {
                                        crate::logger::log(format!(
                                            "  cache creator (single): set_pdf_meta failed for {filename}: {e}"
                                        ));
                                    }
                                }
                                if let Some(bytes) = encode_and_save_with_source_dims(
                                    &res.image,
                                    res.page_size_points.catalog_layout_dims(),
                                    &folder_key,
                                    &catalog,
                                    *pdf_mtime,
                                    *pdf_file_size,
                                    thumb_px,
                                    thumb_quality,
                                    &cover,
                                ) {
                                    size_atomic.fetch_add(bytes as u64, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                }

                done.fetch_add(1, Ordering::Relaxed);
            }
        };
        let _ = self.spawn_cache_creation_worker(hold, build);
    }

    /// The worker owns the quiet wait and its hold from admission to terminal.
    /// No UI frame is required to start or cancel the admitted processing.
    pub(in crate::app) fn spawn_cache_creation_worker(
        &mut self,
        hold: crate::idle_prepare::owner::IdleHold,
        build: impl FnOnce() + Send + 'static,
    ) -> Option<std::thread::JoinHandle<()>> {
        if self.cc.worker_active.swap(true, Ordering::AcqRel) {
            return None;
        }
        self.cc.preparing.store(true, Ordering::Release);
        let completion = CacheCreationCompletion {
            hold: Some(hold),
            active: self.cc.worker_active.clone(),
            finished: self.cc.finished.clone(),
            counting: self.cc.counting.clone(),
            preparing: self.cc.preparing.clone(),
        };
        let cancel = self.cc.cancel.clone();
        match std::thread::Builder::new()
            .name("cache-creator".into())
            .spawn(move || {
                let (quiet_tx, quiet_rx) = std::sync::mpsc::channel();
                completion
                    .hold
                    .as_ref()
                    .unwrap()
                    .notify_when_quiet(move || {
                        let _ = quiet_tx.send(());
                    });
                if quiet_rx.recv().is_err() || cancel.load(Ordering::Acquire) {
                    return;
                }
                completion.preparing.store(false, Ordering::Release);
                build();
            }) {
            Ok(worker) => Some(worker),
            Err(error) => {
                crate::logger::log(format!("cache-creator: worker start failed: {error}"));
                None
            }
        }
    }
}

struct CacheCreationCompletion {
    hold: Option<crate::idle_prepare::owner::IdleHold>,
    active: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    counting: Arc<AtomicBool>,
    preparing: Arc<AtomicBool>,
}
impl Drop for CacheCreationCompletion {
    fn drop(&mut self) {
        self.hold.take();
        self.preparing.store(false, Ordering::Release);
        self.counting.store(false, Ordering::Release);
        self.finished.store(true, Ordering::Release);
        self.active.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod cover_identity_producer_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn bulk_cache_zip_modes_save_the_actual_first_entry_and_each_page_identity() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.thumb_px = 32;
        for full_contents in [false, true] {
            let folder = app
                .tmp
                .path()
                .join(format!("bulk-identity-{full_contents}"));
            std::fs::create_dir(&folder).unwrap();
            let path = folder.join("book.zip");
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(12, 8)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for name in ["02.png", "01.png"] {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(png.get_ref()).unwrap();
            }
            zip.finish().unwrap();
            app.settings.favorites = vec![crate::settings::FavoriteEntry::new(
                "fixture".into(),
                folder.clone(),
            )];
            app.settings.batch_cache_zip_contents = full_contents;
            app.cc.checked = vec![true];
            app.start_cache_creation();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !app.cc.finished.load(Ordering::Relaxed) {
                if std::time::Instant::now() >= deadline {
                    app.cc.cancel.store(true, Ordering::Relaxed);
                    panic!("headless ZIP cache creation did not finish");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(app.cc.done.load(Ordering::Relaxed), 1);
            let cache = crate::catalog::default_cache_dir();
            let parent = crate::catalog::CatalogDb::open_existing_read_only(&cache, &folder)
                .unwrap()
                .unwrap();
            assert_eq!(
                parent.load_one("zipthumb:book.zip").unwrap().unwrap().cover,
                crate::cover_identity::CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
                    &path, "02.png"
                ))
            );
            let pages = crate::catalog::CatalogDb::open_existing_read_only(&cache, &path).unwrap();
            if full_contents {
                let pages = pages.unwrap();
                for name in ["02.png", "01.png"] {
                    assert_eq!(
                        pages.load_one(name).unwrap().unwrap().cover,
                        crate::cover_identity::CoverIdentity::Page(
                            crate::adjustment_db::zip_entry_key(&path, name)
                        )
                    );
                }
            } else {
                assert!(
                    pages.is_none(),
                    "first-only mode must not create a page catalog"
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod raw_quality_sample_tests {
    use super::*;
    use image::GenericImageView;
    use std::io::Write;

    #[test]
    fn raw_quality_samples_use_libraw_for_file_and_zip_without_fallback() {
        let cr2 = PathBuf::from("vendor/raw-samples/1018.cr2");
        let dng = PathBuf::from("vendor/raw-samples/885.dng");
        assert!(
            cr2.is_file() && dng.is_file(),
            "Run .\\scripts\\setup-raw-samples.ps1"
        );
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let (half, size) =
            decode_thumb_quality_sample(ThumbSampleSource::File(cr2), 2048, &executor)
                .unwrap()
                .unwrap();
        assert_eq!(half.dimensions(), (1761, 1174));
        assert!(size > 0);

        let bytes = std::fs::read(dng).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("pages.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        writer
            .start_file("page.dng", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let (preview, size) = decode_thumb_quality_sample(
            ThumbSampleSource::ZipEntry {
                zip_path,
                entry_name: "page.dng".to_owned(),
            },
            512,
            &executor,
        )
        .unwrap()
        .unwrap();
        assert_eq!(preview.dimensions(), (5796, 3870));
        assert_eq!(size, bytes.len() as u64);

        let misleading = temp.path().join("misleading.dng");
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 2))
            .save_with_format(&misleading, image::ImageFormat::Png)
            .unwrap();
        assert!(
            decode_thumb_quality_sample(ThumbSampleSource::File(misleading), 512, &executor,)
                .is_err()
        );
    }
}

#[cfg(all(test, windows))]
mod avif_cache_entry_tests {
    use super::*;
    use image::GenericImageView;
    use std::io::Write;

    #[test]
    fn zip_cache_exif_is_read_once_for_dct_and_legacy_decode_and_never_for_applied_avif() {
        use std::cell::Cell;
        let cancel = Arc::new(AtomicBool::new(false));
        let stats = ScaleStats {
            src_w: 640,
            src_h: 320,
            scale_num: 1,
            out_w: 8,
            out_h: 4,
        };
        for orientation in 1..=8 {
            // DCT success, JPEG full-decode fallback, and an ordinary PNG all
            // enter the exact worker boundary used by both ZIP batch modes.
            for (hint, format, dct) in [
                ("page.jpg", image::ImageFormat::Jpeg, true),
                ("page.jpg", image::ImageFormat::Jpeg, false),
                ("page.png", image::ImageFormat::Png, false),
            ] {
                let mut encoded = std::io::Cursor::new(Vec::new());
                let image = image::DynamicImage::new_rgb8(8, 4);
                image.write_to(&mut encoded, format).unwrap();
                let reads = Cell::new(0);
                let (image, source_dims) = decode_cache_zip_image_with_orientation_reader(
                    encoded.get_ref(),
                    hint,
                    dct.then_some((image, stats)),
                    &cancel,
                    |_| {
                        reads.set(reads.get() + 1);
                        orientation
                    },
                )
                .unwrap();
                assert_eq!(
                    reads.get(),
                    1,
                    "{hint}, dct={dct}, orientation={orientation}"
                );
                let swaps = matches!(orientation, 5..=8);
                assert_eq!(image.dimensions(), if swaps { (4, 8) } else { (8, 4) });
                assert_eq!(
                    source_dims,
                    dct.then_some(if swaps { (320, 640) } else { (640, 320) })
                );
            }
        }
        let bytes = crate::avif_decoder::tests::with_clap_and_mirror(true);
        let reads = Cell::new(0);
        let (image, source_dims) = decode_cache_zip_image_with_orientation_reader(
            &bytes,
            "page.avif",
            None,
            &cancel,
            |_| {
                reads.set(reads.get() + 1);
                6
            },
        )
        .unwrap();
        assert_eq!(reads.get(), 0);
        assert_eq!(image.dimensions(), (64, 32));
        assert_eq!(source_dims, Some((64, 32)));
        let expected =
            crate::avif_decoder::decode_bytes(&bytes, crate::avif_decoder::Workload::Background)
                .unwrap();
        assert_eq!(image.to_rgba8(), expected.to_rgba8());
        cancel.store(true, Ordering::Relaxed);
        assert!(
            decode_cache_zip_image_with_orientation_reader(
                &bytes,
                "page.avif",
                None,
                &cancel,
                |_| {
                    reads.set(reads.get() + 1);
                    6
                },
            )
            .is_none()
        );
        assert_eq!(reads.get(), 0);
    }

    #[test]
    fn avif_quality_and_both_zip_batch_modes_preserve_display_raster() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("page.AVIF");
        let bytes = crate::avif_decoder::tests::with_clap_and_mirror(true);
        std::fs::write(&path, &bytes).unwrap();
        let zip_path = temp.path().join("book.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        writer
            .start_file("page.AVIF", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let expected =
            crate::avif_decoder::decode_bytes(&bytes, crate::avif_decoder::Workload::Background)
                .unwrap();
        assert_eq!(expected.dimensions(), (64, 32));
        for source in [
            ThumbSampleSource::File(path),
            ThumbSampleSource::ZipEntry {
                zip_path: zip_path.clone(),
                entry_name: "page.AVIF".into(),
            },
        ] {
            let (image, size) = decode_thumb_quality_sample(source, 64, &executor)
                .unwrap()
                .unwrap();
            assert_eq!(size, bytes.len() as u64);
            assert_eq!(image.to_rgba8(), expected.to_rgba8());
        }
        let raw = crate::zip_loader::read_entry_bytes(&zip_path, "page.AVIF").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let catalog =
            crate::catalog::CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap();
        // Both start_cache_creation branches use this worker boundary and save
        // path: per-entry ZIP catalog and representative parent catalog key.
        let cover = crate::thumb_loader::cover_identity_for_location(
            &crate::thumb_loader::ReadLocation::ArchiveEntry {
                archive: zip_path.clone(),
                entry: "page.AVIF".into(),
            },
            None,
        );
        for key in ["page.AVIF", "zipthumb:book.zip"] {
            let (image, dims) = decode_cache_zip_image(&raw, "page.AVIF", None, &cancel).unwrap();
            assert_eq!(dims, Some((64, 32)));
            assert_eq!(image.to_rgba8(), expected.to_rgba8());
            assert!(
                encode_and_save_with_source_dims(
                    &image,
                    dims,
                    key,
                    &catalog,
                    1,
                    raw.len() as i64,
                    64,
                    90,
                    &cover,
                )
                .is_some()
            );
            assert_eq!(catalog.load_all().unwrap()[key].source_dims, Some((64, 32)));
            assert_eq!(
                catalog.load_one(key).unwrap().unwrap().cover,
                crate::cover_identity::CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
                    &zip_path,
                    "page.AVIF"
                ),),
            );
        }
        let dct = image::DynamicImage::new_rgb8(8, 4);
        let (image, dims) = decode_cache_zip_image(
            b"",
            "page.jpg",
            Some((
                dct,
                ScaleStats {
                    src_w: 640,
                    src_h: 320,
                    scale_num: 1,
                    out_w: 8,
                    out_h: 4,
                },
            )),
            &cancel,
        )
        .unwrap();
        assert_eq!(image.dimensions(), (8, 4));
        assert_eq!(dims, Some((640, 320)));
        cancel.store(true, Ordering::Relaxed);
        assert!(decode_cache_zip_image(&raw, "page.AVIF", None, &cancel).is_none());
    }
}
