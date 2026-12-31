//! 動画音量ノーマライズの App 制御専用構造体 + handler 群。
//!
//! 共有 POD 型 (`NormalizeUiState` / `NormalizeOverlayState` 等) は
//! `crate::video::normalize_types` に置く (= video → app の依存逆転を防ぐため)。
//! 本ファイルは App が単独で持つ worker handle / mpsc rx / cancel atomic 等の制御構造のみ。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::audio_normalize_db::{AudioNormalizeDb, CachedNormalizeResult, NormalizeDbKey};
use crate::video::normalize_gain::RangeFillStamp;
use crate::video::normalize_scanner::{NormalizeScanError, NormalizeScanProgress};
use crate::video::normalize_types::{NormalizeMeasurement, NormalizeRange, NormalizeResult};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct NormalizeTargetKey {
    pub fs_idx: usize,
    pub file_path: PathBuf,
    pub stream_index: usize,
}

impl NormalizeTargetKey {
    pub(crate) fn new(fs_idx: usize, file_path: PathBuf, stream_index: usize) -> Self {
        Self {
            fs_idx,
            file_path,
            stream_index,
        }
    }
}

pub(crate) struct NormalizeLookupMessage {
    /// The viewer that started the lookup. The key and request epoch identify
    /// the source and the exact player table incarnation inside that viewer.
    pub owner_context_id: crate::app::ViewerContextId,
    pub key: NormalizeTargetKey,
    pub request: crate::video::normalize_gain::NormalizeLookupRequest,
    pub result: Result<Option<CachedNormalizeResult>, String>,
}

/// worker → App の完了通知。
#[derive(Debug)]
pub enum NormalizeMessage {
    /// 長尺動画の先頭側で算出した仮結果。DB には保存しない。
    Provisional(NormalizeResult),
    /// スキャン成功。`NormalizeMeasurement` を DB に保存し gain を適用する。
    Done(NormalizeMeasurement),
    /// FFmpeg / 計算エラー (詳細メッセージ付き)。DB 保存しない、UI 状態は OnUnmeasured に戻す。
    Error(String),
    /// ユーザーキャンセル。DB 保存しない、UI 状態は OnUnmeasured に戻す。
    Cancelled,
}

impl From<Result<NormalizeMeasurement, NormalizeScanError>> for NormalizeMessage {
    fn from(r: Result<NormalizeMeasurement, NormalizeScanError>) -> Self {
        match r {
            Ok(result) => Self::Done(result),
            Err(NormalizeScanError::Cancelled) => Self::Cancelled,
            Err(e) => Self::Error(e.to_string()),
        }
    }
}

/// One App-global range-only job, independent of playback preparation.
#[derive(Clone, Debug)]
pub(crate) struct RangeFillRequest {
    pub owner_context_id: crate::app::ViewerContextId,
    pub path: PathBuf,
    pub stream_index: usize,
    pub default_stream_index: Option<usize>,
    pub stamp: RangeFillStamp,
}

#[derive(Debug)]
pub(crate) enum RangeFillOutcome {
    Done(NormalizeRange),
    Failed(String),
    Cancelled,
}

pub(crate) struct RangeFillState {
    pub request: RangeFillRequest,
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<RangeFillOutcome>,
}

impl Drop for RangeFillState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl RangeFillRequest {
    pub fn run(&self, db_path: &std::path::Path, cancel: Arc<AtomicBool>) -> RangeFillOutcome {
        if cancel.load(Ordering::Acquire) {
            return RangeFillOutcome::Cancelled;
        }
        let result = self.measure_and_store(db_path, &cancel);
        if cancel.load(Ordering::Acquire) {
            return RangeFillOutcome::Cancelled;
        }
        match result {
            Ok(range) => RangeFillOutcome::Done(range),
            Err(error) => RangeFillOutcome::Failed(error),
        }
    }

    fn measure_and_store(
        &self,
        db_path: &std::path::Path,
        cancel: &Arc<AtomicBool>,
    ) -> Result<NormalizeRange, String> {
        let db = AudioNormalizeDb::open_at(db_path).map_err(|error| error.to_string())?;
        let key =
            NormalizeDbKey::for_path(&self.path, self.stamp.target_lufs_milli, self.stream_index)
                .ok_or_else(|| "source metadata unavailable".to_owned())?;
        let base = db
            .lookup_key(&key, self.default_stream_index)
            .map_err(|error| error.to_string())?
            .filter(|base| base.scanned_at == self.stamp.scanned_at)
            .ok_or_else(|| "base measurement changed".to_owned())?;
        if let Some(range) = base.range {
            return Ok(range);
        }
        let measured = crate::video::normalize_scanner::scan_audio_loudness(
            &self.path,
            self.stream_index,
            self.stamp.target_lufs_milli,
            Arc::clone(cancel),
            Arc::new(NormalizeScanProgress::default()),
        )
        .map_err(|error| error.to_string())?;
        let range = measured.range.ok_or_else(|| "LRA unavailable".to_owned())?;
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".to_owned());
        }
        if NormalizeDbKey::for_path(&self.path, self.stamp.target_lufs_milli, self.stream_index)
            .as_ref()
            != Some(&key)
        {
            return Err("source changed".to_owned());
        }
        if !db
            .store_range_if_current(&key, base, range)
            .map_err(|error| error.to_string())?
        {
            return Err("base measurement changed before range save".to_owned());
        }
        Ok(range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_range_1377_worker_preserves_base_and_reuses_saved_range() {
        ffmpeg_the_third::init().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("range.db");
        let source =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tracks/range-mkv.mkv");
        let db = AudioNormalizeDb::open_at(&db_path).unwrap();
        let result = NormalizeResult {
            gain_db: -7.0,
            integrated_lufs: -10.0,
            true_peak_db: -2.0,
            target_lufs_milli: -14000,
        };
        let scanned_at = db
            .upsert(&source, 3, &NormalizeMeasurement::without_range(result))
            .unwrap()
            .unwrap();
        let request = RangeFillRequest {
            owner_context_id: crate::app::ViewerContextId::for_test(0),
            path: source.clone(),
            stream_index: 3,
            default_stream_index: Some(1),
            stamp: RangeFillStamp {
                table_epoch: 1,
                target_lufs_milli: -14000,
                scanned_at,
            },
        };
        let RangeFillOutcome::Done(range) = request.run(&db_path, Arc::new(AtomicBool::new(false)))
        else {
            panic!("range-only measurement must succeed");
        };
        let found = db.lookup(&source, -14000, 3, Some(1)).unwrap();
        assert_eq!(found.result, result);
        assert_eq!(found.scanned_at, scanned_at);
        assert_eq!(found.range, Some(range));
        assert!((range.audio_duration_secs - 6.0).abs() < 0.001);
        assert!(
            matches!(request.run(&db_path, Arc::new(AtomicBool::new(false))),
            RangeFillOutcome::Done(cached) if cached == range)
        );
        assert!(matches!(
            request.run(&db_path, Arc::new(AtomicBool::new(true))),
            RangeFillOutcome::Cancelled
        ));
        db.clear_for(&source).unwrap();
        assert!(matches!(
            request.run(&db_path, Arc::new(AtomicBool::new(false))),
            RangeFillOutcome::Failed(_)
        ));
    }
}
