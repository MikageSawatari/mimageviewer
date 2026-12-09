//! Pure admission and placement facts for the board's CF_HDROP adapter.
use std::path::Path;

use super::geometry::Point;

/// OLE's offered mask belongs to the sender. Never promise a copy when the
/// sender offered only move/link, even if the board can accept the payload.
pub(crate) fn accepts_copy(offered: u32, has_files: bool, accepts_input: bool) -> bool {
    const COPY: u32 = 1;
    offered & COPY != 0 && has_files && accepts_input
}

/// Metadata and canonical image recognition are facts supplied by the worker.
/// This predicate never touches disk or waits for the Susie pool to initialize.
pub(crate) fn accepts_file(path: &Path, is_directory: bool, supports_image: bool) -> bool {
    if is_directory || !supports_image || path.as_os_str().to_string_lossy().contains("://") {
        return false;
    }
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    !crate::folder_tree::is_zip_extension(&extension)
        && !crate::folder_tree::is_pdf_extension(&extension)
        && !crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str())
        && !crate::folder_tree::is_audio_ext(&extension)
}

/// Physical screen coordinates, including negative monitor origins. Only
/// admitted files consume an index. The prepared image owns final work-area
/// fitting after its dimensions are known.
pub(crate) fn staggered_point(point: Point, accepted_index: usize, dpi: u32) -> Point {
    let offset = 20.0 * f64::from(dpi) / 96.0 * accepted_index as f64;
    Point {
        x: point.x + offset,
        y: point.y + offset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_requires_sender_permission_files_and_reducer_admission() {
        for offered in 0..8 {
            for has_files in [false, true] {
                for accepts_input in [false, true] {
                    assert_eq!(
                        accepts_copy(offered, has_files, accepts_input),
                        offered & 1 != 0 && has_files && accepts_input,
                    );
                }
            }
        }
    }

    #[test]
    fn file_filter_excludes_directories_containers_videos_and_unknown_types() {
        for name in [
            "folder.png",
            "archive.zip",
            "archive.cbz",
            "book.PDF",
            "movie.MP4",
            "music.MP3",
            "readme.txt",
            "no_extension",
            "https://example.com/image.png",
        ] {
            let is_directory = name == "folder.png";
            // Even a plugin claiming a container/video cannot admit it.
            assert!(
                !accepts_file(Path::new(name), is_directory, name != "readme.txt"),
                "{name}",
            );
        }
        for name in ["photo.JPG", "image.png", "camera.CR3", "plugin.custom"] {
            assert!(accepts_file(Path::new(name), false, true), "{name}");
            assert!(!accepts_file(Path::new(name), false, false), "{name}");
        }
    }

    #[test]
    fn stagger_uses_accepted_index_and_monitor_dpi_in_physical_pixels() {
        let point = Point {
            x: -500.0,
            y: 300.0,
        };
        assert_eq!(staggered_point(point, 0, 144), point);
        assert_eq!(
            staggered_point(point, 2, 144),
            Point {
                x: -440.0,
                y: 360.0,
            },
        );
        assert_eq!(
            staggered_point(point, 1, 96),
            Point {
                x: -480.0,
                y: 320.0,
            },
        );
    }
}
