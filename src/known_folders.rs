//! Windows の既知フォルダとドライブ一覧を取得する小さなヘルパー。
//!
//! Desktop / Pictures / Downloads / Videos / Music は OneDrive や管理者設定によるリダイレクトを
//! 正しく扱うため Known Folder API を優先し、失敗時だけ USERPROFILE 配下へ
//! フォールバックする。

use std::path::{Path, PathBuf};

use crate::settings::{Settings, StartupFolderMode};

pub const CAPTURE_DESTINATION_NOT_FOUND: &str =
    "保存先はまだありません。最初の保存時に作成します。";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLocation {
    pub label: &'static str,
    pub path: PathBuf,
}

/// フォルダバーの「場所▼」とリモート Home が共有する、表示順を含む列挙結果。
///
/// 表示条件・区切り・既知フォルダの重複除去はこの型の生成時に確定し、各 UI は
/// 描画と遷移だけを担当する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocationMenuEntry {
    DriveList,
    ReadingHistory,
    Bookmarks,
    Rating {
        stars: Vec<u8>,
    },
    Bookshelf,
    FileOrganizeDestinations {
        destinations: Vec<crate::settings::FileOrganizeDestination>,
    },
    Separator,
    QuickLocation(QuickLocation),
    DriveRoot(PathBuf),
}

pub fn location_menu_entries(settings: &Settings) -> Vec<LocationMenuEntry> {
    let desktop = settings.show_location_desktop.then(desktop_dir).flatten();
    let pictures = settings.show_location_pictures.then(pictures_dir).flatten();
    let downloads = settings
        .show_location_downloads
        .then(downloads_dir)
        .flatten();
    let videos = settings.show_location_videos.then(videos_dir).flatten();
    let music = settings.show_location_music.then(music_dir).flatten();
    let drives = settings
        .show_location_drive_roots
        .then(available_drives)
        .unwrap_or_default();
    location_menu_entries_from(
        settings, desktop, pictures, downloads, videos, music, drives,
    )
}

/// Main-only destination; never changes the shared Remote location enumeration.
pub(crate) fn main_capture_locations(
    settings: &Settings,
    browser_default: Option<PathBuf>,
) -> Vec<QuickLocation> {
    main_capture_locations_from(
        settings,
        main_clipboard_capture_location(settings),
        browser_default,
        crate::ref_board::image_history::default_destination(),
    )
}

pub(crate) fn main_clipboard_capture_location(settings: &Settings) -> Option<PathBuf> {
    main_clipboard_capture_location_from(settings, crate::clipboard_capture::default_destination())
}

fn main_clipboard_capture_location_from(
    settings: &Settings,
    resolved_default: Option<PathBuf>,
) -> Option<PathBuf> {
    if settings.clipboard_capture_image_enabled || settings.clipboard_capture_html_enabled {
        settings
            .clipboard_capture_output_dir
            .clone()
            .or(resolved_default)
    } else {
        None
    }
}

/// Cached main-only rows. Remote continues to use location_menu_entries unchanged.
fn main_capture_locations_from(
    settings: &Settings,
    clipboard_default: Option<PathBuf>,
    browser_default: Option<PathBuf>,
    history_default: Option<PathBuf>,
) -> Vec<QuickLocation> {
    let mut rows = Vec::new();
    if let Some(path) = main_clipboard_capture_location_from(settings, clipboard_default) {
        rows.push(QuickLocation {
            label: "クリップボード取り込み",
            path,
        });
    }
    if settings.ref_board_history_enabled
        && let Some(path) = settings.ref_board_history_dir.clone().or(history_default)
    {
        rows.push(QuickLocation {
            label: "付箋ボードの取り込み",
            path,
        });
    }
    if settings.browser_integration_enabled
        && let Some(path) = settings.browser_view_output_dir.clone().or(browser_default)
    {
        rows.push(QuickLocation {
            label: "ブラウザ閲覧",
            path,
        });
    }
    rows
}

fn location_menu_entries_from(
    settings: &Settings,
    desktop: Option<PathBuf>,
    pictures: Option<PathBuf>,
    downloads: Option<PathBuf>,
    videos: Option<PathBuf>,
    music: Option<PathBuf>,
    drives: Vec<PathBuf>,
) -> Vec<LocationMenuEntry> {
    let mut entries = Vec::new();
    if settings.show_location_drive_list {
        entries.push(LocationMenuEntry::DriveList);
    }
    if settings.show_location_reading_history {
        entries.push(LocationMenuEntry::ReadingHistory);
    }
    // 本体にはブックマーク専用の非表示設定がない。
    entries.push(LocationMenuEntry::Bookmarks);
    if settings.show_location_rating {
        entries.push(LocationMenuEntry::Rating {
            stars: (1..=5).collect(),
        });
    }
    if settings.show_location_bookshelf {
        entries.push(LocationMenuEntry::Bookshelf);
    }
    if settings.show_location_file_organize_destinations
        && !settings.file_organize_destinations.is_empty()
    {
        entries.push(LocationMenuEntry::FileOrganizeDestinations {
            destinations: settings.file_organize_destinations.clone(),
        });
    }

    let mut quick_locations = Vec::new();
    if settings.show_location_desktop {
        push_unique_location(&mut quick_locations, "デスクトップ", desktop);
    }
    if settings.show_location_pictures {
        push_unique_location(&mut quick_locations, "ピクチャ", pictures);
    }
    if settings.show_location_downloads {
        push_unique_location(&mut quick_locations, "ダウンロード", downloads);
    }
    if settings.show_location_videos {
        push_unique_location(&mut quick_locations, "ビデオ", videos);
    }
    if settings.show_location_music {
        push_unique_location(&mut quick_locations, "ミュージック", music);
    }
    if !quick_locations.is_empty() {
        entries.push(LocationMenuEntry::Separator);
        entries.extend(
            quick_locations
                .into_iter()
                .map(LocationMenuEntry::QuickLocation),
        );
    }

    if settings.show_location_drive_roots && !drives.is_empty() {
        entries.push(LocationMenuEntry::Separator);
        entries.extend(drives.into_iter().map(LocationMenuEntry::DriveRoot));
    }
    entries
}

pub fn desktop_dir() -> Option<PathBuf> {
    known_folder_or_userprofile("Desktop", KnownFolder::Desktop)
}

pub fn pictures_dir() -> Option<PathBuf> {
    known_folder_or_userprofile("Pictures", KnownFolder::Pictures)
}

/// Startup-only browser policy resolution. Do not verify existence or fall back
/// to USERPROFILE: failure leaves the default output root unavailable.
#[cfg(windows)]
pub(crate) fn pictures_dir_unverified() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};
    unsafe {
        let value = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = value.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(value.0 as *const core::ffi::c_void));
        path
    }
}

#[cfg(not(windows))]
pub(crate) fn pictures_dir_unverified() -> Option<PathBuf> {
    None
}

pub fn downloads_dir() -> Option<PathBuf> {
    known_folder_or_userprofile("Downloads", KnownFolder::Downloads)
}

pub fn videos_dir() -> Option<PathBuf> {
    known_folder_or_userprofile("Videos", KnownFolder::Videos)
}

pub fn music_dir() -> Option<PathBuf> {
    known_folder_or_userprofile("Music", KnownFolder::Music)
}

pub fn quick_locations() -> Vec<QuickLocation> {
    let mut locations = Vec::new();
    push_unique_location(&mut locations, "デスクトップ", desktop_dir());
    push_unique_location(&mut locations, "ピクチャ", pictures_dir());
    push_unique_location(&mut locations, "ダウンロード", downloads_dir());
    push_unique_location(&mut locations, "ビデオ", videos_dir());
    push_unique_location(&mut locations, "ミュージック", music_dir());
    locations
}

pub fn startup_folder(
    mode: StartupFolderMode,
    last_folder: Option<&Path>,
    specific_folder: Option<&Path>,
) -> Option<PathBuf> {
    match mode {
        StartupFolderMode::Previous => last_folder
            .and_then(resolve_startup_last_folder)
            .or_else(desktop_dir),
        StartupFolderMode::Desktop => {
            desktop_dir().or_else(|| last_folder.and_then(resolve_startup_last_folder))
        }
        StartupFolderMode::Specific => specific_folder
            .and_then(resolve_startup_last_folder)
            .or_else(desktop_dir)
            .or_else(|| last_folder.and_then(resolve_startup_last_folder)),
        StartupFolderMode::Drives | StartupFolderMode::ReadingHistory => None,
    }
}

/// 起動フォルダが、前回終了時にいた場所**そのもの**か。
///
/// カーソルの復元は「同じ場所を開き直した」ときだけ意味を持つ。`Previous` 以外のモードにも
/// `last_folder` へ落ちてくる経路があるので、**モードではなく解決結果**で判定する。
///
/// [`resolve_startup_last_folder`] は消えたフォルダを**祖先へ遡上**して返すので、比較相手は
/// 解決後ではなく `last_folder` そのもの。遡上した先へ前のカーソル名を持ち込まないため。
pub fn startup_folder_is_last_folder(resolved: &Path, last_folder: Option<&Path>) -> bool {
    last_folder.is_some_and(|last| crate::folder_tree::path_eq(last, resolved))
}

/// 起動時にカーソルを戻す項目名。戻さないときは `None`。
///
/// 保存側 (`App::cursor_name_to_persist`) と対になる判断で、**同じ
/// [`startup_folder_is_last_folder`] を通す**。片方だけ条件が増えると、保存はするのに
/// 復元しない (またはその逆) という噛み合わない状態になる。
/// 戻す項目名と、分かっていればその行位置。
///
/// 行位置が `None` なのは「一番上の行にいた」ではなく**分からない**。`Some(0)` は本当に
/// 一番上にいたという意味なので、この 2 つを同じ値にしない。分からないときは
/// `apply_scroll_to_selected` が従来どおり見える最小限だけ動かす。
pub fn startup_cursor_hint(
    settings: &Settings,
    resolved_folder: &Path,
) -> Option<(String, Option<u32>)> {
    if !settings.restore_last_cursor {
        return None;
    }
    if !startup_folder_is_last_folder(resolved_folder, settings.last_folder.as_deref()) {
        return None;
    }
    let name = settings
        .last_cursor_name
        .as_ref()
        .filter(|name| !name.is_empty())
        .cloned()?;
    Some((name, settings.last_cursor_rows_above))
}

/// 起動時の last_folder を復元する。フォルダ (または仮想フォルダ ZIP/PDF) がそのまま
/// 開けるならそれを、消えていたら**直近の存在する親フォルダ**を返す。どの親も辿れない
/// (ドライブ自体が無い等) ときだけ None で、呼び出し側が Desktop にフォールバックする。
///
/// 末端サブフォルダだけ削除されたケース (例: `D:\Photos\2024\Jan` の `Jan` だけ消えた)
/// で、いきなり Desktop へ飛ばさず `D:\Photos\2024` を開くための祖先遡上。
fn resolve_startup_last_folder(path: &Path) -> Option<PathBuf> {
    crate::folder_tree::resolve_openable_path(path)
}

fn push_unique_location(
    locations: &mut Vec<QuickLocation>,
    label: &'static str,
    path: Option<PathBuf>,
) {
    let Some(path) = path else {
        return;
    };
    if locations
        .iter()
        .any(|existing| crate::folder_tree::path_eq(&existing.path, &path))
    {
        return;
    }
    locations.push(QuickLocation { label, path });
}

#[derive(Clone, Copy)]
enum KnownFolder {
    Desktop,
    Pictures,
    Downloads,
    Videos,
    Music,
}

fn known_folder_or_userprofile(fallback_name: &str, folder: KnownFolder) -> Option<PathBuf> {
    existing_folder_or_fallback(platform_known_folder(folder), || {
        userprofile_child(fallback_name)
    })
}

fn existing_folder_or_fallback(
    known: Option<PathBuf>,
    fallback: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    known
        .filter(|p| p.is_dir())
        .or_else(|| fallback().filter(|p| p.is_dir()))
}

fn userprofile_child(name: &str) -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|p| PathBuf::from(p).join(name))
}

#[cfg(windows)]
fn platform_known_folder(folder: KnownFolder) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos,
        KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };

    let folder_id = match folder {
        KnownFolder::Desktop => &FOLDERID_Desktop,
        KnownFolder::Pictures => &FOLDERID_Pictures,
        KnownFolder::Downloads => &FOLDERID_Downloads,
        KnownFolder::Videos => &FOLDERID_Videos,
        KnownFolder::Music => &FOLDERID_Music,
    };

    unsafe {
        let pwstr = SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None).ok()?;
        let path = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path
    }
}

#[cfg(not(windows))]
fn platform_known_folder(folder: KnownFolder) -> Option<PathBuf> {
    let name = match folder {
        KnownFolder::Desktop => "Desktop",
        KnownFolder::Pictures => "Pictures",
        KnownFolder::Downloads => "Downloads",
        KnownFolder::Videos => "Videos",
        KnownFolder::Music => "Music",
    };
    userprofile_child(name)
}

#[cfg(windows)]
pub fn available_drives() -> Vec<PathBuf> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows::core::PCWSTR;

    const DRIVE_UNKNOWN: u32 = 0;
    const DRIVE_NO_ROOT_DIR: u32 = 1;

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if drive_type == DRIVE_UNKNOWN || drive_type == DRIVE_NO_ROOT_DIR {
            continue;
        }
        drives.push(PathBuf::from(root));
    }
    drives
}

#[cfg(not(windows))]
pub fn available_drives() -> Vec<PathBuf> {
    vec![PathBuf::from("/")]
}

#[cfg(test)]
mod tests {
    #[test]
    fn board_history_locations_require_enabled_and_resolved_destination_and_never_change_remote() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("not-created");
        let mut settings = Settings::default();
        let remote =
            super::location_menu_entries_from(&settings, None, None, None, None, None, vec![]);
        for clipboard in [false, true] {
            for browser in [false, true] {
                for history in [false, true] {
                    settings.clipboard_capture_image_enabled = clipboard;
                    settings.browser_integration_enabled = browser;
                    settings.ref_board_history_enabled = history;
                    let rows = super::main_capture_locations_from(
                        &settings,
                        Some(path.clone()),
                        Some(path.clone()),
                        Some(path.clone()),
                    );
                    let expected: Vec<_> = [
                        (clipboard, "クリップボード取り込み"),
                        (history, "付箋ボードの取り込み"),
                        (browser, "ブラウザ閲覧"),
                    ]
                    .into_iter()
                    .filter_map(|(enabled, label)| enabled.then_some(label))
                    .collect();
                    assert_eq!(rows.iter().map(|r| r.label).collect::<Vec<_>>(), expected);
                    assert_eq!(
                        super::location_menu_entries_from(
                            &settings,
                            None,
                            None,
                            None,
                            None,
                            None,
                            vec![]
                        ),
                        remote
                    );
                }
            }
        }
        settings.clipboard_capture_image_enabled = false;
        settings.browser_integration_enabled = false;
        settings.ref_board_history_enabled = true;
        assert!(super::main_capture_locations_from(&settings, None, None, None).is_empty());
        settings.ref_board_history_dir = Some(path.clone());
        assert_eq!(
            super::main_capture_locations_from(&settings, None, None, None)[0].path,
            path
        );
        assert!(!path.exists());
    }
    #[test]
    fn browser818_location_main_rows_keep_clipboard_then_browser_and_remote_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = crate::settings::Settings::default();
        let remote =
            super::location_menu_entries_from(&settings, None, None, None, None, None, vec![]);
        for clipboard in [false, true] {
            for browser in [false, true] {
                settings.clipboard_capture_image_enabled = clipboard;
                settings.browser_integration_enabled = browser;
                let rows = super::main_capture_locations_from(
                    &settings,
                    Some(root.path().join("clipboard")),
                    Some(root.path().join("browser")),
                    None,
                );
                let expected: Vec<_> = [
                    (clipboard, "クリップボード取り込み"),
                    (browser, "ブラウザ閲覧"),
                ]
                .into_iter()
                .filter_map(|(enabled, label)| enabled.then_some(label))
                .collect();
                assert_eq!(
                    rows.iter().map(|row| row.label).collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(
                    super::location_menu_entries_from(
                        &settings,
                        None,
                        None,
                        None,
                        None,
                        None,
                        vec![]
                    ),
                    remote
                );
            }
        }
        settings.browser_view_output_dir = Some(root.path().join("explicit"));
        let rows = super::main_capture_locations_from(&settings, None, None, None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, root.path().join("explicit"));
        settings.browser_view_output_dir = None;
        assert!(super::main_capture_locations_from(&settings, None, None, None).is_empty());
        assert!(!root.path().join("explicit").exists());
        assert!(!root.path().join("browser").exists());
    }
    #[test]
    fn clipboard_capture_location_is_main_only_and_either_switch_enables_it() {
        let mut settings = crate::settings::Settings::default();
        let shared =
            super::location_menu_entries_from(&settings, None, None, None, None, None, vec![]);
        for (image, html) in [(false, false), (true, false), (false, true), (true, true)] {
            settings.clipboard_capture_image_enabled = image;
            settings.clipboard_capture_html_enabled = html;
            settings.clipboard_capture_output_dir = Some(PathBuf::from("C:/clipboard"));
            let remote =
                super::location_menu_entries_from(&settings, None, None, None, None, None, vec![]);
            assert_eq!(
                remote, shared,
                "Remote locations must not depend on capture switches"
            );
            if image || html {
                assert_eq!(
                    super::main_clipboard_capture_location(&settings),
                    Some(PathBuf::from("C:/clipboard"))
                );
            } else {
                assert_eq!(super::main_clipboard_capture_location(&settings), None);
            }
        }
    }

    #[test]
    fn clipboard_capture_default_location_is_hidden_until_resolved() {
        let mut settings = Settings {
            clipboard_capture_image_enabled: true,
            ..Settings::default()
        };
        let resolved = PathBuf::from("C:/Pictures/mimageviewer/clipboard");
        assert_eq!(
            super::main_clipboard_capture_location_from(&settings, None),
            None
        );
        assert_eq!(
            super::main_clipboard_capture_location_from(&settings, Some(resolved.clone())),
            Some(resolved)
        );
        settings.clipboard_capture_output_dir = Some(PathBuf::from("D:/explicit"));
        assert_eq!(
            super::main_clipboard_capture_location_from(&settings, None),
            Some(PathBuf::from("D:/explicit"))
        );
    }
    use super::{
        LocationMenuEntry, QuickLocation, location_menu_entries_from, push_unique_location,
        startup_cursor_hint, startup_folder, startup_folder_is_last_folder,
    };
    use crate::settings::{Settings, StartupFolderMode};
    use std::path::PathBuf;

    #[test]
    fn quick_locations_skip_duplicates() {
        let mut locations = vec![QuickLocation {
            label: "デスクトップ",
            path: PathBuf::from(r"C:\Users\me\Desktop"),
        }];
        push_unique_location(
            &mut locations,
            "ダウンロード",
            Some(PathBuf::from(r"C:\Users\me\Desktop")),
        );
        assert_eq!(locations.len(), 1);
    }

    #[test]
    fn location_menu_entries_follow_core_order_and_separators() {
        let settings = Settings::default();
        let entries = location_menu_entries_from(
            &settings,
            Some(PathBuf::from(r"C:\Users\me\Desktop")),
            Some(PathBuf::from(r"C:\Users\me\Pictures")),
            Some(PathBuf::from(r"C:\Users\me\Downloads")),
            Some(PathBuf::from(r"C:\Users\me\Videos")),
            Some(PathBuf::from(r"C:\Users\me\Music")),
            vec![PathBuf::from(r"C:\"), PathBuf::from(r"D:\")],
        );
        assert_eq!(
            entries,
            vec![
                LocationMenuEntry::DriveList,
                LocationMenuEntry::ReadingHistory,
                LocationMenuEntry::Bookmarks,
                LocationMenuEntry::Rating {
                    stars: vec![1, 2, 3, 4, 5],
                },
                LocationMenuEntry::Bookshelf,
                LocationMenuEntry::Separator,
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "デスクトップ",
                    path: PathBuf::from(r"C:\Users\me\Desktop"),
                }),
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "ピクチャ",
                    path: PathBuf::from(r"C:\Users\me\Pictures"),
                }),
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "ダウンロード",
                    path: PathBuf::from(r"C:\Users\me\Downloads"),
                }),
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "ビデオ",
                    path: PathBuf::from(r"C:\Users\me\Videos"),
                }),
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "ミュージック",
                    path: PathBuf::from(r"C:\Users\me\Music"),
                }),
                LocationMenuEntry::Separator,
                LocationMenuEntry::DriveRoot(PathBuf::from(r"C:\")),
                LocationMenuEntry::DriveRoot(PathBuf::from(r"D:\")),
            ]
        );
    }

    #[test]
    fn location_menu_entries_apply_settings_and_skip_missing_or_duplicate_folders() {
        let mut settings = Settings::default();
        settings.show_location_drive_list = false;
        settings.show_location_reading_history = false;
        settings.show_location_rating = false;
        settings.show_location_bookshelf = false;
        settings.show_location_downloads = true;
        settings.show_location_drive_roots = false;
        let duplicate = PathBuf::from(r"C:\Users\me\Desktop");
        let entries = location_menu_entries_from(
            &settings,
            Some(duplicate.clone()),
            None,
            Some(duplicate.clone()),
            None,
            Some(duplicate.clone()),
            vec![PathBuf::from(r"C:\")],
        );
        assert_eq!(
            entries,
            vec![
                LocationMenuEntry::Bookmarks,
                LocationMenuEntry::Separator,
                LocationMenuEntry::QuickLocation(QuickLocation {
                    label: "デスクトップ",
                    path: duplicate,
                }),
            ]
        );
    }

    #[test]
    fn missing_quick_locations_do_not_leave_a_separator() {
        let settings = Settings {
            show_location_drive_roots: false,
            ..Settings::default()
        };
        let entries = location_menu_entries_from(&settings, None, None, None, None, None, vec![]);
        assert!(!entries.iter().any(|entry| matches!(
            entry,
            LocationMenuEntry::Separator | LocationMenuEntry::QuickLocation(_)
        )));
    }

    #[test]
    fn every_location_setting_removes_its_shared_menu_entry() {
        type DisableSetting = fn(&mut Settings);
        type MatchesEntry = fn(&LocationMenuEntry) -> bool;

        let cases: [(&str, DisableSetting, MatchesEntry); 10] = [
            (
                "show_location_drive_list",
                |settings| settings.show_location_drive_list = false,
                |entry| matches!(entry, LocationMenuEntry::DriveList),
            ),
            (
                "show_location_reading_history",
                |settings| settings.show_location_reading_history = false,
                |entry| matches!(entry, LocationMenuEntry::ReadingHistory),
            ),
            (
                "show_location_rating",
                |settings| settings.show_location_rating = false,
                |entry| matches!(entry, LocationMenuEntry::Rating { .. }),
            ),
            (
                "show_location_bookshelf",
                |settings| settings.show_location_bookshelf = false,
                |entry| matches!(entry, LocationMenuEntry::Bookshelf),
            ),
            (
                "show_location_desktop",
                |settings| settings.show_location_desktop = false,
                |entry| matches!(entry, LocationMenuEntry::QuickLocation(location) if location.label == "デスクトップ"),
            ),
            (
                "show_location_pictures",
                |settings| settings.show_location_pictures = false,
                |entry| matches!(entry, LocationMenuEntry::QuickLocation(location) if location.label == "ピクチャ"),
            ),
            (
                "show_location_downloads",
                |settings| settings.show_location_downloads = false,
                |entry| matches!(entry, LocationMenuEntry::QuickLocation(location) if location.label == "ダウンロード"),
            ),
            (
                "show_location_videos",
                |settings| settings.show_location_videos = false,
                |entry| matches!(entry, LocationMenuEntry::QuickLocation(location) if location.label == "ビデオ"),
            ),
            (
                "show_location_music",
                |settings| settings.show_location_music = false,
                |entry| matches!(entry, LocationMenuEntry::QuickLocation(location) if location.label == "ミュージック"),
            ),
            (
                "show_location_drive_roots",
                |settings| settings.show_location_drive_roots = false,
                |entry| matches!(entry, LocationMenuEntry::DriveRoot(_)),
            ),
        ];

        for (name, disable, matches_entry) in cases {
            let mut settings = Settings::default();
            let baseline = location_menu_entries_from(
                &settings,
                Some(PathBuf::from(r"C:\Users\me\Desktop")),
                Some(PathBuf::from(r"C:\Users\me\Pictures")),
                Some(PathBuf::from(r"C:\Users\me\Downloads")),
                Some(PathBuf::from(r"C:\Users\me\Videos")),
                Some(PathBuf::from(r"C:\Users\me\Music")),
                vec![PathBuf::from(r"C:\")],
            );
            assert!(
                baseline.iter().any(matches_entry),
                "{name} must have a baseline entry"
            );

            disable(&mut settings);
            let hidden = location_menu_entries_from(
                &settings,
                Some(PathBuf::from(r"C:\Users\me\Desktop")),
                Some(PathBuf::from(r"C:\Users\me\Pictures")),
                Some(PathBuf::from(r"C:\Users\me\Downloads")),
                Some(PathBuf::from(r"C:\Users\me\Videos")),
                Some(PathBuf::from(r"C:\Users\me\Music")),
                vec![PathBuf::from(r"C:\")],
            );
            assert!(
                !hidden.iter().any(matches_entry),
                "{name} must hide the shared entry"
            );
        }
    }

    #[test]
    fn known_folder_resolution_prefers_redirect_and_falls_back_only_to_existing_directories() {
        let temp = tempfile::tempdir().unwrap();
        let redirected = temp.path().join("redirected");
        let fallback = temp.path().join("fallback");
        let file = temp.path().join("file");
        let missing = temp.path().join("missing");
        std::fs::create_dir(&redirected).unwrap();
        std::fs::create_dir(&fallback).unwrap();
        std::fs::write(&file, b"not a directory").unwrap();
        assert_eq!(
            super::existing_folder_or_fallback(Some(redirected.clone()), || {
                panic!("a valid Known Folder must not use USERPROFILE")
            }),
            Some(redirected)
        );
        for known in [None, Some(missing.clone()), Some(file.clone())] {
            assert_eq!(
                super::existing_folder_or_fallback(known.clone(), || Some(fallback.clone())),
                Some(fallback.clone())
            );
            for fallback in [None, Some(missing.clone()), Some(file.clone())] {
                assert_eq!(
                    super::existing_folder_or_fallback(known.clone(), || fallback),
                    None
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn media_known_folders_match_windows_shell_and_existing_fallbacks() {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            FOLDERID_Music, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        };
        for (id, name, resolved) in [
            (FOLDERID_Videos, "Videos", super::videos_dir()),
            (FOLDERID_Music, "Music", super::music_dir()),
        ] {
            let known = unsafe {
                SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None)
                    .ok()
                    .and_then(|value| {
                        let path = value.to_string().ok().map(PathBuf::from);
                        CoTaskMemFree(Some(value.0 as *const core::ffi::c_void));
                        path
                    })
            };
            assert_eq!(
                resolved,
                super::existing_folder_or_fallback(known, || super::userprofile_child(name))
            );
        }
    }

    #[test]
    fn startup_folder_specific_uses_existing_folder() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let chosen = startup_folder(StartupFolderMode::Specific, None, Some(tmp.path()))
            .expect("existing specific folder should be returned");
        assert_eq!(chosen, tmp.path());
    }

    #[test]
    fn startup_folder_drives_is_virtual_and_returns_none() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        assert_eq!(
            startup_folder(
                StartupFolderMode::Drives,
                Some(tmp.path()),
                Some(tmp.path())
            ),
            None
        );
    }

    /// 復元側の判断。設定 OFF・別の場所・名前が無い、のどれでも `None`。
    #[test]
    fn the_startup_cursor_hint_needs_the_setting_and_the_same_place() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let folder = tmp.path().join("Photos");
        std::fs::create_dir_all(&folder).expect("mkdir");

        let mut settings = Settings::default();
        assert!(
            settings.restore_last_cursor,
            "既定 ON。旧設定を読んだ利用者も serde default で ON になる"
        );
        settings.last_folder = Some(folder.clone());
        settings.last_cursor_name = Some("b.jpg".to_string());
        settings.last_cursor_rows_above = Some(3);
        assert_eq!(
            startup_cursor_hint(&settings, &folder),
            Some(("b.jpg".to_string(), Some(3)))
        );

        // 行位置だけ分からない場合。**`Some(0)` にしない** — 0 は「一番上の行にいた」で、
        // 分からないのとは別。分からないときは従来どおり見える最小限だけ動かす。
        settings.last_cursor_rows_above = None;
        assert_eq!(
            startup_cursor_hint(&settings, &folder),
            Some(("b.jpg".to_string(), None))
        );
        settings.last_cursor_rows_above = Some(0);
        assert_eq!(
            startup_cursor_hint(&settings, &folder),
            Some(("b.jpg".to_string(), Some(0)))
        );

        settings.restore_last_cursor = false;
        assert_eq!(startup_cursor_hint(&settings, &folder), None);
        settings.restore_last_cursor = true;

        // 別の場所を開くなら、前回の名前は無関係。
        assert_eq!(startup_cursor_hint(&settings, tmp.path()), None);

        // 保存側が「対にならない」と判断して破棄した後。
        settings.last_cursor_name = None;
        assert_eq!(startup_cursor_hint(&settings, &folder), None);

        // 空文字は名前として使えない (items のどれにも一致しないので実害は無いが、
        // 「復元した」と誤解する状態を作らない)。
        settings.last_cursor_name = Some(String::new());
        assert_eq!(startup_cursor_hint(&settings, &folder), None);
    }

    /// 前回いた場所をそのまま開いたときだけ true。カーソル復元の可否はこれで決まる。
    #[test]
    fn the_cursor_belongs_to_the_place_we_actually_reopened() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let folder = tmp.path().join("Photos");
        std::fs::create_dir_all(&folder).expect("mkdir");

        assert!(startup_folder_is_last_folder(&folder, Some(&folder)));
        // Windows の大文字小文字非区別。`path_eq` に委ねているのでここは確認だけ。
        let shouted = std::path::PathBuf::from(folder.to_string_lossy().to_uppercase());
        assert!(startup_folder_is_last_folder(&shouted, Some(&folder)));
        // 初回起動 (last_folder が無い) では復元する相手がいない。
        assert!(!startup_folder_is_last_folder(&folder, None));
        // 別の場所を開いたなら、前回のカーソル名は使えない。
        assert!(!startup_folder_is_last_folder(tmp.path(), Some(&folder)));
    }

    /// 末端フォルダが消えて**祖先へ遡上**したときは復元しない。
    ///
    /// `resolve_startup_last_folder` は開けない場所を親へ辿るので、素朴に「起動フォルダが
    /// 決まったなら前回の続き」と扱うと、消えたフォルダのカーソル名を親フォルダへ
    /// 持ち込むことになる。判定を解決**後**ではなく `last_folder` そのものと突き合わせて
    /// いるのはこのため。
    #[test]
    fn walking_up_to_a_surviving_ancestor_does_not_carry_the_cursor() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let parent = tmp.path().join("Photos");
        std::fs::create_dir_all(&parent).expect("mkdir");
        let gone = parent.join("2024-Jan");

        let resolved = startup_folder(StartupFolderMode::Previous, Some(&gone), None)
            .expect("親へ遡上して開けるはず");
        assert_eq!(resolved, parent, "この前提が崩れたらテストの意味が変わる");
        assert!(!startup_folder_is_last_folder(&resolved, Some(&gone)));
    }

    #[test]
    fn startup_folder_reading_history_is_virtual_and_returns_none() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        assert_eq!(
            startup_folder(
                StartupFolderMode::ReadingHistory,
                Some(tmp.path()),
                Some(tmp.path())
            ),
            None
        );
    }
    #[test]
    fn file_organize_destinations_location_visibility_and_order() {
        use crate::settings::FileOrganizeDestination;
        let mut settings = Settings::default();
        let entries = |settings: &Settings| {
            location_menu_entries_from(settings, None, None, None, None, None, Vec::new())
        };
        let is_destinations = |entry: &LocationMenuEntry| {
            matches!(entry, LocationMenuEntry::FileOrganizeDestinations { .. })
        };
        assert!(settings.show_location_file_organize_destinations);
        assert!(!entries(&settings).iter().any(is_destinations));
        settings.file_organize_destinations = vec![
            FileOrganizeDestination {
                name: "要確認".into(),
                path: PathBuf::from(r"Z:\unreachable"),
            },
            FileOrganizeDestination {
                name: "保管".into(),
                path: PathBuf::from(r"C:\archive"),
            },
            FileOrganizeDestination {
                name: "要確認".into(),
                path: PathBuf::from(r"Z:\unreachable"),
            },
        ];
        let visible = entries(&settings);
        assert_eq!(
            visible.last(),
            Some(&LocationMenuEntry::FileOrganizeDestinations {
                destinations: settings.file_organize_destinations.clone(),
            })
        );
        assert_eq!(visible[visible.len() - 2], LocationMenuEntry::Bookshelf);
        settings.show_location_file_organize_destinations = false;
        assert!(!entries(&settings).iter().any(is_destinations));
    }
}
