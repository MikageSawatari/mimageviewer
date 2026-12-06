//! Export dimensions and timing, shared by the settings UI and the worker.
use super::model::{
    FLIPBOOK_MAX_FRAMES, FLIPBOOK_SPEEDS, FlipbookMode, FlipbookOrder, flipbook_frame_at,
};
use crate::rotation_db::Rotation;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ExportFormat {
    #[default]
    Mp4,
    Gif,
}

impl ExportFormat {
    pub(crate) const ALL: [Self; 2] = [Self::Mp4, Self::Gif];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Gif => "GIF",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ExportAspect {
    #[default]
    First,
    Landscape,
    Portrait,
    Square,
    FourFive,
}

impl ExportAspect {
    pub(crate) const ALL: [Self; 5] = [
        Self::First,
        Self::Landscape,
        Self::Portrait,
        Self::Square,
        Self::FourFive,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::First => "先頭のコマに合わせる",
            Self::Landscape => "16:9",
            Self::Portrait => "9:16",
            Self::Square => "1:1",
            Self::FourFive => "4:5",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ExportDestination {
    SameAsSource { subfolder: String },
    Folder { path: PathBuf },
}

impl Default for ExportDestination {
    fn default() -> Self {
        Self::SameAsSource {
            subfolder: String::new(),
        }
    }
}

impl ExportDestination {
    /// Path/string work only: resolving the preview never touches the filesystem.
    pub(crate) fn directory(&self, first: &FrameExportMetadata) -> PathBuf {
        match self {
            Self::SameAsSource { subfolder } => {
                let parent = first.visible_source_path.parent().unwrap_or(Path::new(""));
                if subfolder.is_empty() {
                    parent.to_owned()
                } else {
                    parent.join(crate::capture::basename_from_text(subfolder))
                }
            }
            Self::Folder { path } => path.clone(),
        }
    }
}

pub(crate) type FlipbookOverwrite = crate::export_batch::OverwritePolicy;

/// Frozen per frame, so filtering unreadable frames also updates export naming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameExportMetadata {
    pub(crate) visible_source_path: PathBuf,
    pub(crate) filename: String,
    pub(crate) dirname: String,
    pub(crate) source_ext: String,
}

impl FrameExportMetadata {
    pub(crate) fn new(
        source: &crate::books::CompositeSource,
        visible_source_path: PathBuf,
        filename: String,
        dirname: String,
    ) -> Self {
        Self {
            visible_source_path,
            filename,
            dirname,
            source_ext: crate::export_batch::source_ext(source),
        }
    }

    pub(crate) fn preview_stem(&self, template: &str) -> String {
        crate::export_batch::preview_template_stem(
            template,
            &self.filename,
            &self.dirname,
            &self.source_ext,
            1,
        )
    }

    pub(crate) fn item_stem(&self, template: &str, datetime: Option<&(String, String)>) -> String {
        crate::export_batch::template_stem(
            template,
            &self.filename,
            &self.dirname,
            &self.source_ext,
            1,
            datetime,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ExportOptions {
    pub(crate) format: ExportFormat,
    pub(crate) mp4_long_edge: u32,
    pub(crate) gif_long_edge: u32,
    pub(crate) aspect: ExportAspect,
    /// None chooses the smallest repeat count reaching three seconds.
    pub(crate) repeats: Option<u32>,
    pub(crate) destination: ExportDestination,
    pub(crate) mp4_template: String,
    pub(crate) gif_template: String,
    pub(crate) overwrite: FlipbookOverwrite,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            mp4_long_edge: 1280,
            gif_long_edge: 480,
            aspect: ExportAspect::First,
            repeats: None,
            destination: ExportDestination::default(),
            mp4_template: "<filename>_flipbook".into(),
            gif_template: "<filename>_flipbook_gif".into(),
            overwrite: FlipbookOverwrite::Rename,
        }
    }
}

impl ExportOptions {
    pub(crate) fn template(&self) -> &str {
        match self.format {
            ExportFormat::Mp4 => &self.mp4_template,
            ExportFormat::Gif => &self.gif_template,
        }
    }

    pub(crate) fn template_mut(&mut self) -> &mut String {
        match self.format {
            ExportFormat::Mp4 => &mut self.mp4_template,
            ExportFormat::Gif => &mut self.gif_template,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ExportPlayback {
    pub(crate) count: usize,
    pub(crate) fps: u32,
    pub(crate) mode: FlipbookMode,
    pub(crate) order: FlipbookOrder,
    pub(crate) seed: u64,
    pub(crate) cycle: u64,
}

/// Original decoded dimensions, before saved rotation and texture downsizing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SourceDimensions {
    pub(crate) source_size: [u32; 2],
    pub(crate) rotation: Rotation,
    /// PDF raster dimensions describe its aspect, not an intrinsic pixel limit.
    pub(crate) is_pdf: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ExportPlan {
    pub(crate) format: ExportFormat,
    pub(crate) size: [u32; 2],
    pub(crate) steps: u32,
    pub(crate) base: u64,
    /// MP4 encoder rate. GIF timing is represented by gif_delay_ticks instead.
    pub(crate) out_fps: u32,
    pub(crate) copies: u32,
    pub(crate) repeats: u32,
    pub(crate) max_repeats: u32,
    pub(crate) duration_secs: f64,
    pub(crate) bitrate: u32,
    pub(crate) playback: ExportPlayback,
}

impl ExportPlan {
    pub(crate) fn new(
        playback: ExportPlayback,
        options: &ExportOptions,
        first: SourceDimensions,
    ) -> Self {
        assert!((1..=FLIPBOOK_MAX_FRAMES).contains(&playback.count));
        assert!(FLIPBOOK_SPEEDS.contains(&playback.fps));
        let count = playback.count as u32;
        let period = match playback.mode {
            FlipbookMode::Loop | FlipbookMode::Once => count,
            FlipbookMode::PingPong => (2 * count).saturating_sub(2).max(1),
        };
        let can_repeat = options.format == ExportFormat::Mp4 && playback.mode != FlipbookMode::Once;
        let max_repeats = if can_repeat {
            (140 * playback.fps / period).clamp(1, 99)
        } else {
            1
        };
        let repeats = if can_repeat {
            options
                .repeats
                .unwrap_or_else(|| (3 * playback.fps).div_ceil(period))
                .clamp(1, max_repeats)
        } else {
            1
        };
        let steps = repeats * period;
        let base = if playback.mode == FlipbookMode::Loop {
            playback.cycle.saturating_mul(u64::from(count))
        } else {
            0
        };
        let out_fps = match options.format {
            ExportFormat::Mp4 => playback.fps * 24_u32.div_ceil(playback.fps),
            ExportFormat::Gif => playback.fps.min(50),
        };
        let copies = match options.format {
            ExportFormat::Mp4 => out_fps / playback.fps,
            ExportFormat::Gif => 1,
        };
        let size = canvas_size(options, first);
        let bitrate = (u64::from(size[0]) * u64::from(size[1]))
            .saturating_mul(10)
            .clamp(2_000_000, 16_000_000) as u32;
        let duration_secs = match options.format {
            ExportFormat::Mp4 => f64::from(steps * copies) / f64::from(out_fps),
            ExportFormat::Gif => f64::from(steps * fixed_gif_delay_ticks(playback.fps)) / 100.0,
        };
        Self {
            format: options.format,
            size,
            steps,
            base,
            out_fps,
            copies,
            repeats,
            max_repeats,
            duration_secs,
            bitrate,
            playback,
        }
    }

    pub(crate) fn frame_index(&self, relative_step: u32) -> usize {
        assert!(relative_step < self.steps);
        flipbook_frame_at(
            self.base.saturating_add(u64::from(relative_step)),
            self.playback.count,
            self.playback.mode,
            self.playback.order,
            self.playback.seed,
        )
        .frame_index
    }

    /// Every GIF frame has the same delay, rounded to centiseconds (half up).
    pub(crate) fn gif_delay_ticks(&self, relative_step: u32) -> u32 {
        assert!(self.format == ExportFormat::Gif && relative_step < self.steps);
        fixed_gif_delay_ticks(self.playback.fps)
    }

    pub(crate) fn total_frames(&self) -> u32 {
        self.steps * self.copies
    }

    pub(crate) fn warnings(&self, bytes: Option<u64>) -> Vec<&'static str> {
        let mut warnings = Vec::new();
        match self.format {
            ExportFormat::Mp4 => {
                if self.duration_secs < 3.0 || self.duration_secs > 140.0 {
                    warnings.push("投稿先によっては受け付けられない長さです");
                }
                if bytes.is_some_and(|bytes| bytes > 300_000_000) {
                    warnings
                        .push("投稿先によっては受け付けられないファイルの大きさです (300 MB 超)");
                }
            }
            ExportFormat::Gif => {
                if self.steps > 350 {
                    warnings.push("投稿先によっては受け付けられないコマ数です (350 コマ超)");
                }
                if (u64::from(self.size[0]) * u64::from(self.size[1]))
                    .saturating_mul(u64::from(self.steps))
                    > 300_000_000
                {
                    warnings.push("投稿先によっては受け付けられない寸法とコマ数です");
                }
                if bytes.is_some_and(|bytes| bytes > 15_000_000) {
                    warnings
                        .push("投稿先によっては受け付けられないファイルの大きさです (15 MB 超)");
                }
                if self.playback.mode == FlipbookMode::Loop
                    && self.playback.order == FlipbookOrder::Shuffle
                {
                    warnings.push("GIF は同じ並びを繰り返します");
                }
            }
        }
        warnings
    }

    pub(crate) fn summary(&self) -> String {
        match self.format {
            ExportFormat::Mp4 => format!(
                "{}×{}・{} fps・{:.1} 秒・{} コマ",
                self.size[0], self.size[1], self.out_fps, self.duration_secs, self.steps
            ),
            ExportFormat::Gif => {
                let mut summary = format!(
                    "{}×{}・{} コマ・{:.1} 秒",
                    self.size[0],
                    self.size[1],
                    self.total_frames(),
                    self.duration_secs
                );
                let ticks = self.gif_delay_ticks(0);
                if ticks * self.playback.fps != 100 {
                    let actual = format!("{:.2}", 100.0 / f64::from(ticks));
                    let actual = actual.trim_end_matches('0').trim_end_matches('.');
                    summary.push_str(&format!("・実際は {actual} 枚/秒"));
                }
                summary
            }
        }
    }
}

fn fixed_gif_delay_ticks(fps: u32) -> u32 {
    ((100 + fps / 2) / fps).max(2)
}

fn canvas_size(options: &ExportOptions, first: SourceDimensions) -> [u32; 2] {
    let source_size = first.source_size.map(|side| side.max(1));
    let rotated = match first.rotation {
        Rotation::Cw90 | Rotation::Cw270 => [source_size[1], source_size[0]],
        Rotation::None | Rotation::Cw180 => source_size,
    };
    let mut long_edge = match options.format {
        ExportFormat::Mp4 => options.mp4_long_edge,
        ExportFormat::Gif => options.gif_long_edge,
    }
    .max(1);
    let ratio = match options.aspect {
        ExportAspect::First => {
            if !first.is_pdf {
                long_edge = long_edge.min(rotated[0].max(rotated[1]));
            }
            rotated
        }
        ExportAspect::Landscape => [16, 9],
        ExportAspect::Portrait => [9, 16],
        ExportAspect::Square => [1, 1],
        ExportAspect::FourFive => [4, 5],
    };
    let divisor = u64::from(ratio[0].max(ratio[1]));
    ratio.map(|side| {
        let side = (u64::from(long_edge) * u64::from(side) / divisor) as u32;
        match options.format {
            ExportFormat::Mp4 => (side / 2 * 2).max(2),
            ExportFormat::Gif => side.max(1),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::model::{flipbook_frame_dims, flipbook_sequence};
    use super::*;

    fn metadata(source: &crate::books::CompositeSource) -> FrameExportMetadata {
        FrameExportMetadata::new(
            source,
            crate::export_batch::source_path(source).to_owned(),
            "page".into(),
            "books".into(),
        )
    }

    #[test]
    fn flipbook_export_options_default_and_serde_preserve_all_choices() {
        let default = ExportOptions::default();
        assert_eq!(
            default.destination,
            ExportDestination::SameAsSource {
                subfolder: String::new()
            }
        );
        assert_eq!(default.mp4_template, "<filename>_flipbook");
        assert_eq!(default.gif_template, "<filename>_flipbook_gif");
        assert_eq!(default.template(), "<filename>_flipbook");
        assert_eq!(default.overwrite, FlipbookOverwrite::Rename);
        assert_eq!(
            serde_json::from_str::<ExportOptions>("{}").unwrap(),
            default
        );
        let old = serde_json::from_str::<ExportOptions>(
            r#"{"format":"Gif","gif_long_edge":320,"template":"ignored_legacy_value"}"#,
        )
        .unwrap();
        assert_eq!(old.format, ExportFormat::Gif);
        assert_eq!(old.gif_long_edge, 320);
        assert_eq!(old.destination, default.destination);
        assert_eq!(old.mp4_template, default.mp4_template);
        assert_eq!(old.gif_template, default.gif_template);
        assert_eq!(old.template(), "<filename>_flipbook_gif");
        for overwrite in [
            FlipbookOverwrite::Rename,
            FlipbookOverwrite::Skip,
            FlipbookOverwrite::Replace,
        ] {
            let options = ExportOptions {
                format: ExportFormat::Gif,
                aspect: ExportAspect::FourFive,
                mp4_long_edge: 1920,
                gif_long_edge: 720,
                repeats: Some(7),
                destination: ExportDestination::Folder {
                    path: "C:/output".into(),
                },
                mp4_template: "<dirname>_<filename>_<num:2>".into(),
                gif_template: "gif_<filename>_<num:3>".into(),
                overwrite,
            };
            assert_eq!(
                serde_json::from_str::<ExportOptions>(&serde_json::to_string(&options).unwrap())
                    .unwrap(),
                options
            );
        }
    }

    #[test]
    fn flipbook_export_templates_are_independent_for_each_format() {
        let mut options = ExportOptions::default();
        *options.template_mut() = "mp4_<filename>".into();
        options.format = ExportFormat::Gif;
        assert_eq!(options.template(), "<filename>_flipbook_gif");
        *options.template_mut() = "gif_<filename>".into();
        options.format = ExportFormat::Mp4;
        assert_eq!(options.template(), "mp4_<filename>");
        options.format = ExportFormat::Gif;
        assert_eq!(options.template(), "gif_<filename>");
    }

    #[test]
    fn flipbook_export_directories_follow_each_source_and_sanitize_subfolder() {
        use crate::books::CompositeSource;
        let sources = [
            CompositeSource::File {
                path: "C:/images/page.PNG".into(),
            },
            CompositeSource::ZipEntry {
                zip_path: "C:/books/book.zip".into(),
                entry_name: "pages/page.JPEG".into(),
            },
            CompositeSource::PdfPage {
                pdf_path: "C:/docs/book.pdf".into(),
                page_num: 2,
                password: None,
            },
        ];
        for source in sources {
            let first = metadata(&source);
            let parent = crate::export_batch::source_path(&source).parent().unwrap();
            assert_eq!(ExportDestination::default().directory(&first), parent);
            let subfolder = "bad/:*?name";
            assert_eq!(
                ExportDestination::SameAsSource {
                    subfolder: subfolder.into()
                }
                .directory(&first),
                parent.join(crate::capture::basename_from_text(subfolder))
            );
            let folder = PathBuf::from("D:/output");
            assert_eq!(
                ExportDestination::Folder {
                    path: folder.clone()
                }
                .directory(&first),
                folder
            );
        }
    }

    #[test]
    fn flipbook_export_metadata_tokens_use_first_retained_frame() {
        let first = metadata(&crate::books::CompositeSource::File {
            path: "C:/first/a.gif".into(),
        });
        let mut second = metadata(&crate::books::CompositeSource::File {
            path: "D:/second/b.JPG".into(),
        });
        second.filename = "b".into();
        let mut retained = vec![first, second];
        retained.remove(0);
        let first = &retained[0];
        assert_eq!(
            ExportDestination::default().directory(first),
            PathBuf::from("D:/second")
        );
        assert_eq!(
            first.preview_stem("<dirname>_<filename>_<num>_<num:2>_<ext>.<ext>"),
            "books_b_0001_01_jpg"
        );
        assert_eq!(first.preview_stem("<date>_<time>.<ext>"), "<date>_<time>");
        assert_eq!(
            first.item_stem(
                "<date>_<time>_<num>.<ext>",
                Some(&("20261206".into(), "123456".into()))
            ),
            "20261206_123456_0001"
        );
    }

    fn playback(count: usize, fps: u32, mode: FlipbookMode) -> ExportPlayback {
        ExportPlayback {
            count,
            fps,
            mode,
            order: FlipbookOrder::List,
            seed: 42,
            cycle: 0,
        }
    }

    fn first() -> SourceDimensions {
        SourceDimensions {
            source_size: [4000, 3000],
            rotation: Rotation::None,
            is_pdf: false,
        }
    }

    #[test]
    fn flipbook_export_mp4_fps_is_smallest_valid_multiple_at_all_speeds() {
        let expected = [
            24, 24, 24, 24, 25, 24, 24, 30, 24, 30, 40, 24, 30, 40, 50, 60,
        ];
        for (fps, expected) in FLIPBOOK_SPEEDS.into_iter().zip(expected) {
            let plan = ExportPlan::new(
                playback(13, fps, FlipbookMode::Loop),
                &ExportOptions::default(),
                first(),
            );
            assert_eq!(plan.out_fps, expected);
            assert!((24..=60).contains(&plan.out_fps));
            assert_eq!(plan.out_fps % fps, 0);
            assert!(!(24..plan.out_fps).any(|candidate| candidate % fps == 0));
            assert_eq!(plan.copies * fps, plan.out_fps);
        }
    }

    #[test]
    fn flipbook_export_gif_delay_is_fixed_half_up_at_all_speeds() {
        let expected_ticks = [100, 50, 33, 25, 20, 17, 13, 10, 8, 7, 5, 4, 3, 3, 2, 2];
        for (fps, expected_ticks) in FLIPBOOK_SPEEDS.into_iter().zip(expected_ticks) {
            for mode in FlipbookMode::ALL {
                let options = ExportOptions {
                    format: ExportFormat::Gif,
                    ..Default::default()
                };
                let plan = ExportPlan::new(playback(137, fps, mode), &options, first());
                let delays: Vec<_> = (0..plan.steps)
                    .map(|step| plan.gif_delay_ticks(step))
                    .collect();
                assert!(
                    delays
                        .iter()
                        .all(|&delay| delay == expected_ticks && delay >= 2)
                );
                let duration = f64::from(delays.iter().sum::<u32>()) / 100.0;
                assert_eq!(duration, f64::from(plan.steps * expected_ticks) / 100.0);
                assert_eq!(duration, plan.duration_secs);
                assert_eq!(plan.total_frames(), plan.steps);
                assert_eq!(plan.repeats, 1);
                assert_eq!(
                    plan.summary().contains("実際は"),
                    expected_ticks * fps != 100
                );
            }
        }
        let plan = ExportPlan::new(
            playback(4, 40, FlipbookMode::Loop),
            &ExportOptions {
                format: ExportFormat::Gif,
                ..Default::default()
            },
            first(),
        );
        assert_eq!(
            (0..4)
                .map(|step| plan.gif_delay_ticks(step))
                .collect::<Vec<_>>(),
            [3, 3, 3, 3]
        );
    }

    #[test]
    fn flipbook_export_canvas_covers_every_aspect_format_and_rotation() {
        for format in ExportFormat::ALL {
            let long_edge = if format == ExportFormat::Mp4 {
                1280
            } else {
                480
            };
            for aspect in ExportAspect::ALL {
                for rotation in [
                    Rotation::None,
                    Rotation::Cw90,
                    Rotation::Cw180,
                    Rotation::Cw270,
                ] {
                    let options = ExportOptions {
                        format,
                        aspect,
                        ..Default::default()
                    };
                    let source = SourceDimensions {
                        rotation,
                        ..first()
                    };
                    let plan =
                        ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, source);
                    let ratio = match aspect {
                        ExportAspect::First
                            if matches!(rotation, Rotation::Cw90 | Rotation::Cw270) =>
                        {
                            [3, 4]
                        }
                        ExportAspect::First => [4, 3],
                        ExportAspect::Landscape => [16, 9],
                        ExportAspect::Portrait => [9, 16],
                        ExportAspect::Square => [1, 1],
                        ExportAspect::FourFive => [4, 5],
                    };
                    let expected = ratio.map(|side| {
                        let side = long_edge * side / ratio[0].max(ratio[1]);
                        if format == ExportFormat::Mp4 {
                            side / 2 * 2
                        } else {
                            side
                        }
                    });
                    assert_eq!(plan.size, expected, "{format:?} {aspect:?} {rotation:?}");
                }
            }
        }
    }

    #[test]
    fn flipbook_export_first_uses_source_dimensions_and_pdf_only_supplies_aspect() {
        for format in ExportFormat::ALL {
            let options = ExportOptions {
                format,
                ..Default::default()
            };
            for rotation in [
                Rotation::None,
                Rotation::Cw90,
                Rotation::Cw180,
                Rotation::Cw270,
            ] {
                let source = SourceDimensions {
                    source_size: [101, 51],
                    rotation,
                    is_pdf: false,
                };
                let plan = ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, source);
                let expected = if format == ExportFormat::Mp4 {
                    [100, 50]
                } else {
                    [101, 51]
                };
                assert_eq!(
                    plan.size,
                    if matches!(rotation, Rotation::Cw90 | Rotation::Cw270) {
                        [expected[1], expected[0]]
                    } else {
                        expected
                    }
                );
                assert!(plan.size.into_iter().max().unwrap() <= 101);
            }
            let texture = flipbook_frame_dims(
                first().source_size,
                Rotation::None,
                [100, 100],
                1000,
                100_000,
            );
            assert!(texture.into_iter().max().unwrap() < 100);
            let plan = ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, first());
            let long_edge = if format == ExportFormat::Mp4 {
                1280
            } else {
                480
            };
            assert_eq!(plan.size, [long_edge, long_edge * 3 / 4]);
            let pdf = SourceDimensions {
                source_size: [80, 40],
                is_pdf: true,
                ..first()
            };
            let plan = ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, pdf);
            assert_eq!(plan.size, [long_edge, long_edge / 2]);
            let rotated_pdf = SourceDimensions {
                rotation: Rotation::Cw90,
                ..pdf
            };
            let plan = ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, rotated_pdf);
            assert_eq!(plan.size, [long_edge / 2, long_edge]);
            for source_size in [[1, 1], [u32::MAX, 1], [1, u32::MAX]] {
                let plan = ExportPlan::new(
                    playback(3, 12, FlipbookMode::Loop),
                    &options,
                    SourceDimensions {
                        source_size,
                        ..first()
                    },
                );
                assert!(
                    plan.size
                        .into_iter()
                        .all(|side| side >= if format == ExportFormat::Mp4 { 2 } else { 1 })
                );
                if format == ExportFormat::Mp4 {
                    assert!(plan.size.into_iter().all(|side| side % 2 == 0));
                }
            }
        }
    }

    #[test]
    fn flipbook_export_steps_default_repeats_and_limits() {
        for count in [2, 3, 7, 1000] {
            for fps in FLIPBOOK_SPEEDS {
                for mode in FlipbookMode::ALL {
                    let plan = ExportPlan::new(
                        playback(count, fps, mode),
                        &ExportOptions::default(),
                        first(),
                    );
                    let period = if mode == FlipbookMode::PingPong {
                        count as u32 * 2 - 2
                    } else {
                        count as u32
                    };
                    assert_eq!(plan.steps, period * plan.repeats);
                    if mode == FlipbookMode::Once {
                        assert_eq!((plan.repeats, plan.max_repeats), (1, 1));
                    } else {
                        assert_eq!(plan.max_repeats, (140 * fps / period).clamp(1, 99));
                        assert!(plan.duration_secs >= 3.0);
                        assert!(
                            plan.repeats == 1
                                || f64::from((plan.repeats - 1) * period) / f64::from(fps) < 3.0
                        );
                        for repeats in [0, 1, 99, u32::MAX] {
                            let explicit = ExportPlan::new(
                                playback(count, fps, mode),
                                &ExportOptions {
                                    repeats: Some(repeats),
                                    ..Default::default()
                                },
                                first(),
                            );
                            assert_eq!(explicit.repeats, repeats.clamp(1, plan.max_repeats));
                        }
                    }
                }
            }
        }
        let long = ExportPlan::new(
            playback(1000, 1, FlipbookMode::Loop),
            &ExportOptions::default(),
            first(),
        );
        assert_eq!(long.repeats, 1);
        assert!(long.duration_secs > 140.0);
        let max = ExportPlan::new(
            playback(2, 60, FlipbookMode::Loop),
            &ExportOptions {
                repeats: Some(u32::MAX),
                ..Default::default()
            },
            first(),
        );
        assert_eq!((max.max_repeats, max.repeats), (99, 99));
    }

    #[test]
    fn flipbook_export_bitrate_clamp_and_mp4_equal_frame_times() {
        for (long_edge, expected) in [(100, 2_000_000), (1280, 9_216_000), (1920, 16_000_000)] {
            let options = ExportOptions {
                mp4_long_edge: long_edge,
                aspect: ExportAspect::Landscape,
                ..Default::default()
            };
            let plan = ExportPlan::new(playback(3, 12, FlipbookMode::Loop), &options, first());
            assert_eq!(plan.bitrate, expected);
        }
        for fps in FLIPBOOK_SPEEDS {
            for mode in FlipbookMode::ALL {
                let plan =
                    ExportPlan::new(playback(7, fps, mode), &ExportOptions::default(), first());
                assert_eq!(plan.total_frames(), plan.steps * plan.copies);
                assert_eq!(
                    plan.duration_secs,
                    f64::from(plan.total_frames()) / f64::from(plan.out_fps)
                );
                if mode == FlipbookMode::Once {
                    assert_eq!(plan.steps, 7);
                    assert_eq!(plan.duration_secs, 7.0 / f64::from(fps));
                }
            }
        }
    }

    #[test]
    fn flipbook_export_indices_match_playback_all_modes_orders_and_nonzero_cycles() {
        for format in ExportFormat::ALL {
            for count in [2, 3, 31] {
                for mode in FlipbookMode::ALL {
                    for order in FlipbookOrder::ALL {
                        for cycle in [0, 2, 5] {
                            let playback = ExportPlayback {
                                order,
                                cycle,
                                ..playback(count, 12, mode)
                            };
                            let options = ExportOptions {
                                format,
                                repeats: Some(3),
                                ..Default::default()
                            };
                            let plan = ExportPlan::new(playback, &options, first());
                            let expected_base = if mode == FlipbookMode::Loop {
                                cycle * count as u64
                            } else {
                                0
                            };
                            assert_eq!(plan.base, expected_base);
                            for step in 0..plan.steps {
                                assert_eq!(
                                    plan.frame_index(step),
                                    flipbook_frame_at(
                                        expected_base + u64::from(step),
                                        count,
                                        mode,
                                        order,
                                        playback.seed
                                    )
                                    .frame_index
                                );
                            }
                        }
                    }
                }
            }
        }
        let playback = ExportPlayback {
            order: FlipbookOrder::Shuffle,
            cycle: 2,
            ..playback(31, 12, FlipbookMode::Loop)
        };
        let mp4 = ExportPlan::new(
            playback,
            &ExportOptions {
                repeats: Some(3),
                ..Default::default()
            },
            first(),
        );
        for cycle in 2..5 {
            let sequence = flipbook_sequence(31, FlipbookOrder::Shuffle, playback.seed, cycle);
            assert_eq!(
                ((cycle - 2) as u32 * 31..(cycle - 1) as u32 * 31)
                    .map(|step| mp4.frame_index(step))
                    .collect::<Vec<_>>(),
                sequence
            );
        }
        let gif = ExportPlan::new(
            playback,
            &ExportOptions {
                format: ExportFormat::Gif,
                repeats: Some(3),
                ..Default::default()
            },
            first(),
        );
        assert_eq!(gif.steps, 31);
        assert_eq!(
            (0..gif.steps)
                .map(|step| gif.frame_index(step))
                .collect::<Vec<_>>(),
            flipbook_sequence(31, FlipbookOrder::Shuffle, playback.seed, 2)
        );
    }

    #[test]
    fn flipbook_export_warnings_observe_duration_frames_texels_and_actual_bytes() {
        let mp4 = |count, fps| {
            ExportPlan::new(
                playback(count, fps, FlipbookMode::Once),
                &ExportOptions::default(),
                first(),
            )
        };
        assert_eq!(mp4(2, 1).warnings(None).len(), 1);
        assert!(mp4(3, 1).warnings(None).is_empty());
        assert!(mp4(140, 1).warnings(None).is_empty());
        assert_eq!(mp4(141, 1).warnings(None).len(), 1);
        assert!(mp4(3, 1).warnings(Some(300_000_000)).is_empty());
        assert_eq!(mp4(3, 1).warnings(Some(300_000_001)).len(), 1);
        let gif = |count, long_edge, mode| {
            ExportPlan::new(
                playback(count, 12, mode),
                &ExportOptions {
                    format: ExportFormat::Gif,
                    gif_long_edge: long_edge,
                    aspect: ExportAspect::Square,
                    ..Default::default()
                },
                first(),
            )
        };
        assert!(gif(350, 100, FlipbookMode::Loop).warnings(None).is_empty());
        assert_eq!(gif(351, 100, FlipbookMode::Loop).warnings(None).len(), 1);
        assert!(gif(300, 1000, FlipbookMode::Loop).warnings(None).is_empty());
        assert_eq!(gif(301, 1000, FlipbookMode::Loop).warnings(None).len(), 1);
        let once = gif(300, 1000, FlipbookMode::Once);
        assert_eq!(once.total_frames(), 300);
        assert!(once.warnings(None).is_empty());
        assert!(once.warnings(Some(15_000_000)).is_empty());
        assert_eq!(once.warnings(Some(15_000_001)).len(), 1);
        for mode in FlipbookMode::ALL {
            for order in FlipbookOrder::ALL {
                let playback = ExportPlayback {
                    order,
                    ..playback(3, 60, mode)
                };
                let plan = ExportPlan::new(
                    playback,
                    &ExportOptions {
                        format: ExportFormat::Gif,
                        ..Default::default()
                    },
                    first(),
                );
                assert_eq!(
                    plan.warnings(None).len(),
                    usize::from(mode == FlipbookMode::Loop && order == FlipbookOrder::Shuffle)
                );
            }
        }
    }

    #[test]
    fn flipbook_export_summary_counts_source_steps_separately_from_encoded_frames() {
        let options = ExportOptions {
            aspect: ExportAspect::Landscape,
            repeats: Some(1),
            ..Default::default()
        };
        let plan = ExportPlan::new(playback(50, 12, FlipbookMode::Loop), &options, first());
        assert_eq!(plan.total_frames(), 100);
        assert_eq!(plan.summary(), "1280×720・24 fps・4.2 秒・50 コマ");
        let plan = ExportPlan::new(
            playback(50, 12, FlipbookMode::Loop),
            &ExportOptions {
                format: ExportFormat::Gif,
                ..options
            },
            first(),
        );
        assert_eq!(
            plan.summary(),
            "480×270・50 コマ・4.0 秒・実際は 12.5 枚/秒"
        );
    }
}
