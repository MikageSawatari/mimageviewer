//! Shipped icon resources. Keep entries and resource IDs even if a color is
//! eventually removed from the preferences UI: existing taskbar pins use them.
//! AppUserModelID suffixes are also permanent shipped identities. Never change
//! or reuse them, or derive them from keys: taskbar pins retain these IDs.
//! Shared with both build scripts; keep this module dependency-free.

pub struct AppIconEntry {
    pub key: &'static str,
    pub display_name: &'static str,
    pub resource_id: u16,
    pub app_id_suffix: Option<&'static str>,
    pub png_bytes: &'static [u8],
    pub ico_path: &'static str,
}

pub const APP_ICON_PALETTE: [AppIconEntry; 7] = [
    AppIconEntry {
        key: "pink",
        display_name: "ピンク",
        resource_id: 1,
        app_id_suffix: None,
        png_bytes: include_bytes!("../assets/icon.png"),
        ico_path: "assets/icon.ico",
    },
    AppIconEntry {
        key: "sky",
        display_name: "スカイブルー",
        resource_id: 2001,
        app_id_suffix: Some("Sky"),
        png_bytes: include_bytes!("../assets/app-icons/miv-sky.png"),
        ico_path: "assets/app-icons/miv-sky.ico",
    },
    AppIconEntry {
        key: "green",
        display_name: "グリーン",
        resource_id: 2002,
        app_id_suffix: Some("Green"),
        png_bytes: include_bytes!("../assets/app-icons/miv-green.png"),
        ico_path: "assets/app-icons/miv-green.ico",
    },
    AppIconEntry {
        key: "orange",
        display_name: "オレンジ",
        resource_id: 2003,
        app_id_suffix: Some("Orange"),
        png_bytes: include_bytes!("../assets/app-icons/miv-orange.png"),
        ico_path: "assets/app-icons/miv-orange.ico",
    },
    AppIconEntry {
        key: "navy",
        display_name: "ネイビー",
        resource_id: 2004,
        app_id_suffix: Some("Navy"),
        png_bytes: include_bytes!("../assets/app-icons/miv-navy.png"),
        ico_path: "assets/app-icons/miv-navy.ico",
    },
    AppIconEntry {
        key: "teal",
        display_name: "ティール",
        resource_id: 2005,
        app_id_suffix: Some("Teal"),
        png_bytes: include_bytes!("../assets/app-icons/miv-teal.png"),
        ico_path: "assets/app-icons/miv-teal.ico",
    },
    AppIconEntry {
        key: "graphite",
        display_name: "グラファイト",
        resource_id: 2006,
        app_id_suffix: Some("Graphite"),
        png_bytes: include_bytes!("../assets/app-icons/miv-graphite.png"),
        ico_path: "assets/app-icons/miv-graphite.ico",
    },
];
