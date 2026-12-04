use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobManifest {
    pub schema: u32,
    pub task_id: Uuid,
    pub source: ManifestSource,
    pub output: ManifestOutput,
    pub options: ManifestOptions,
    pub progress: ManifestProgress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<SegmentPlan>,
    #[serde(default)]
    pub segments: Vec<SegmentEntry>,
    pub updated_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestSource {
    pub file_name: String,
    pub size: u64,
    pub mtime_unix_ms: u64,
    pub head_tail_sha256: String,
    pub time_base: TimeBase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestOutput {
    pub final_path: PathBuf,
    pub sidecar_path: PathBuf,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestOptions {
    pub scale: u32,
    pub model: String,
    pub quality_level: u8,
    pub container: String,
    pub video_codec: String,
    pub encoder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestProgress {
    pub estimated_frames: u64,
    pub completed_frames: u64,
    pub next_output_frame_index: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentPlan {
    pub strategy: SegmentPlanStrategy,
    pub state: SegmentPlanState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_progress_pts: Option<i64>,
    #[serde(default)]
    pub segments: Vec<PlannedSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode: Option<DecodeCompatibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_per_segment: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_fps: Option<TimeBase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodeCompatibility {
    #[serde(default)]
    pub ffmpeg_fingerprint: String,
    #[serde(default)]
    pub decoder_name: String,
    #[serde(default)]
    pub requested_threads: Option<DecoderThreads>,
    #[serde(default)]
    pub resolved_threads: Option<DecoderThreads>,
    #[serde(default)]
    pub logical_cpu_count: Option<i32>,
    #[serde(default)]
    pub processing_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecoderThreads {
    #[serde(default = "missing_thread_value")]
    pub count: i32,
    #[serde(default = "missing_thread_value")]
    pub kind: i32,
}

fn missing_thread_value() -> i32 {
    -1
}

impl DecodeCompatibility {
    pub fn is_valid(&self) -> bool {
        !self.ffmpeg_fingerprint.is_empty()
            && !self.decoder_name.is_empty()
            && self.processing_version > 0
            && self.logical_cpu_count.is_some_and(|count| count > 0)
            && [&self.requested_threads, &self.resolved_threads]
                .iter()
                .all(|threads| {
                    threads
                        .as_ref()
                        .is_some_and(|t| t.count >= 0 && t.kind >= 0)
                })
    }
}

impl SegmentPlan {
    pub fn validate_sequential(&self) -> Result<(), String> {
        if self.strategy != SegmentPlanStrategy::SequentialDecode
            || !self
                .decode
                .as_ref()
                .is_some_and(DecodeCompatibility::is_valid)
            || !self.frames_per_segment.is_some_and(|count| count > 0)
            || !self
                .output_fps
                .is_some_and(|fps| fps.num > 0 && fps.den > 0)
        {
            return Err(
                "invalid sequential segment manifest: missing compatibility fields".to_owned(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentPlanStrategy {
    SequentialDecode,
    SourceKeyframeSnap,
    TimeBased,
    FrameBased,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentPlanState {
    Planning,
    Complete,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedSegment {
    pub index: u32,
    pub target_start_frame: u64,
    pub target_end_frame_exclusive: u64,
    pub target_start_pts: i64,
    pub target_end_pts: i64,
    #[serde(default)]
    pub seek_start_frame: u64,
    pub seek_start_pts: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentEntry {
    pub index: u32,
    pub path: PathBuf,
    pub state: SegmentState,
    pub output_frame_start: u64,
    pub output_frame_count: u64,
    pub output_total_pts_ticks: i64,
    pub output_time_base: TimeBase,
    pub source_start_pts: i64,
    pub source_last_pts: i64,
    pub size: u64,
    pub mtime_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_started_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_frame_sha256: Option<String>,
    #[serde(default)]
    pub eof: Option<bool>,
}

pub struct ReusableSegments<'a> {
    pub segments: Vec<&'a SegmentEntry>,
    pub frames: u64,
    pub complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentState {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "[i64; 2]", into = "[i64; 2]")]
pub struct TimeBase {
    pub num: i32,
    pub den: i32,
}

impl TimeBase {
    pub fn new(num: i32, den: i32) -> Self {
        Self { num, den }
    }
}

impl From<[i64; 2]> for TimeBase {
    fn from(value: [i64; 2]) -> Self {
        Self {
            num: value[0] as i32,
            den: value[1] as i32,
        }
    }
}

impl From<TimeBase> for [i64; 2] {
    fn from(value: TimeBase) -> Self {
        [value.num as i64, value.den as i64]
    }
}

impl JobManifest {
    pub fn new(
        task_id: Uuid,
        source: ManifestSource,
        output: ManifestOutput,
        options: ManifestOptions,
        estimated_frames: u64,
    ) -> Self {
        Self {
            schema: MANIFEST_SCHEMA_VERSION,
            task_id,
            source,
            output,
            options,
            progress: ManifestProgress {
                estimated_frames,
                completed_frames: 0,
                next_output_frame_index: 0,
            },
            plan: None,
            segments: Vec::new(),
            updated_unix_ms: now_unix_ms(),
        }
    }

    pub fn is_supported_schema(&self) -> bool {
        self.schema == MANIFEST_SCHEMA_VERSION
    }

    pub fn plan_is_complete(&self, work_dir: &Path) -> bool {
        self.reusable_segments(work_dir)
            .is_ok_and(|prefix| prefix.complete)
    }

    /// The sole completion/prefix rule. Never trust the preflight estimate or
    /// the legacy plan's ranges. Only canonical files inside this work dir count.
    pub fn reusable_segments(&self, work_dir: &Path) -> Result<ReusableSegments<'_>, String> {
        let plan = self
            .plan
            .as_ref()
            .ok_or("missing sequential segment plan")?;
        plan.validate_sequential()?;
        if self.segments.iter().any(|s| {
            s.state == SegmentState::Done
                && (s
                    .first_frame_sha256
                    .as_ref()
                    .is_none_or(|hash| hash.is_empty())
                    || s.eof.is_none())
        }) {
            return Err(
                "invalid sequential segment manifest: missing frame hash or EOF marker".to_owned(),
            );
        }
        let mut done: Vec<_> = self
            .segments
            .iter()
            .filter(|s| s.state == SegmentState::Done)
            .collect();
        done.sort_by_key(|s| s.index);
        let mut prefix = ReusableSegments {
            segments: Vec::new(),
            frames: 0,
            complete: false,
        };
        let mut position = 0;
        while position < done.len() {
            let segment = done[position];
            let expected_index = prefix.segments.len() as u32;
            // A duplicate invalidates that index, including its first entry.
            if segment.index != expected_index
                || done
                    .get(position + 1)
                    .is_some_and(|next| next.index == segment.index)
                || segment.output_frame_start != prefix.frames
                || segment.output_frame_count == 0
                || (segment.eof == Some(true) && position + 1 != done.len())
            {
                break;
            }
            let expected_path =
                PathBuf::from("segments").join(super::paths::segment_file_name(segment.index));
            if segment.path != expected_path
                || !work_dir.join(&expected_path).metadata().is_ok_and(|meta| {
                    meta.is_file() && meta.len() > 0 && meta.len() == segment.size
                })
            {
                break;
            }
            prefix.frames = prefix
                .frames
                .checked_add(segment.output_frame_count)
                .ok_or("invalid sequential segment manifest: frame count overflow")?;
            prefix.segments.push(segment);
            position += 1;
            if segment.eof == Some(true) {
                prefix.complete = position == done.len();
                break;
            }
        }
        Ok(prefix)
    }

    pub fn save_atomic(&mut self, path: &Path) -> io::Result<()> {
        self.updated_unix_ms = now_unix_ms();
        save_json_atomic(path, self)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        load_json(path)
    }
}

pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}tmp",
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| format!("{ext}."))
            .unwrap_or_default()
    ));
    let json = serde_json::to_string_pretty(value).map_err(io_other)?;
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path).or_else(|err| {
        let _ = fs::remove_file(&tmp);
        Err(err)
    })
}

pub fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<T> {
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(io_invalid_data)
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn io_invalid_data(err: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err)
}

fn io_other(err: serde_json::Error) -> io::Error {
    io::Error::other(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> JobManifest {
        let task_id = Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap();
        let mut manifest = JobManifest::new(
            task_id,
            ManifestSource {
                file_name: "movie.mp4".to_owned(),
                size: 123,
                mtime_unix_ms: 456,
                head_tail_sha256: "abcd".to_owned(),
                time_base: TimeBase::new(1, 24_000),
            },
            ManifestOutput {
                final_path: PathBuf::from("movie.miv.mkv"),
                sidecar_path: PathBuf::from("movie.miv.json"),
                width: 2560,
                height: 1440,
            },
            ManifestOptions {
                scale: 4,
                model: "realesrgan_anime6b".to_owned(),
                quality_level: 3,
                container: "mkv".to_owned(),
                video_codec: "av1".to_owned(),
                encoder: "libsvtav1".to_owned(),
            },
            240,
        );
        manifest.plan = Some(SegmentPlan {
            decode: None,
            frames_per_segment: None,
            output_fps: None,
            strategy: SegmentPlanStrategy::SourceKeyframeSnap,
            state: SegmentPlanState::Complete,
            scan_progress_pts: Some(120120),
            segments: vec![PlannedSegment {
                index: 0,
                target_start_frame: 0,
                target_end_frame_exclusive: 120,
                target_start_pts: 0,
                target_end_pts: 120120,
                seek_start_frame: 0,
                seek_start_pts: 0,
            }],
        });
        manifest.segments.push(SegmentEntry {
            index: 0,
            path: PathBuf::from("segments/000000.mkv"),
            state: SegmentState::Done,
            output_frame_start: 0,
            output_frame_count: 120,
            output_total_pts_ticks: 120120,
            output_time_base: TimeBase::new(1, 24_000),
            source_start_pts: 0,
            source_last_pts: 119119,
            size: 123456,
            mtime_unix_ms: 789,
            worker_id: None,
            worker_pid: None,
            worker_started_unix_ms: None,
            first_frame_sha256: None,
            eof: None,
        });
        manifest
    }

    #[test]
    fn time_base_serializes_as_json_array() {
        let json = serde_json::to_string(&TimeBase::new(1, 24_000)).unwrap();
        assert_eq!(json, "[1,24000]");

        let parsed: TimeBase = serde_json::from_str("[1001,24000]").unwrap();
        assert_eq!(parsed.num, 1001);
        assert_eq!(parsed.den, 24_000);
    }

    #[test]
    fn manifest_roundtrips_with_plan_and_segment_metadata() {
        let manifest = sample_manifest();
        let json = serde_json::to_string_pretty(&manifest).unwrap();

        assert!(json.contains("\"strategy\": \"source_keyframe_snap\""));
        assert!(json.contains("\"output_time_base\": ["));

        let parsed: JobManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, manifest);
        assert!(!parsed.plan_is_complete(tempfile::tempdir().unwrap().path()));
    }

    #[test]
    fn atomic_save_and_load_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("movie.miv.work")
            .join("job.miv-upscale.json");
        let mut manifest = sample_manifest();

        manifest.save_atomic(&path).unwrap();
        let loaded = JobManifest::load(&path).unwrap();

        assert_eq!(loaded.task_id, manifest.task_id);
        assert_eq!(loaded.source.time_base, TimeBase::new(1, 24_000));
    }

    #[test]
    fn unsupported_schema_is_reported() {
        let mut manifest = sample_manifest();
        manifest.schema = 99;

        assert!(!manifest.is_supported_schema());
    }
}
