use mimageviewer_agent_ipc::*;
use serde_json::json;

#[test]
fn media_request_defaults_preserve_the_v9_folder_wire() {
    let old = json!({"type":"list_folder","path":"C:/movies","subresource":null,"limit":null,"cursor":null});
    let command: Command = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(command, Command::ListFolder { media: false, .. }));
    let serialized = serde_json::to_value(&command).unwrap();
    assert!(serialized.get("media").is_none());
    let mut explicit = old.clone();
    explicit["media"] = json!(false);
    assert_eq!(
        serde_json::from_value::<Command>(explicit).unwrap(),
        command
    );
    let mut enabled = old.clone();
    enabled["media"] = json!(true);
    assert!(matches!(
        serde_json::from_value::<Command>(enabled).unwrap(),
        Command::ListFolder { media: true, .. }
    ));
    for value in [json!(null), json!(1), json!("true")] {
        let mut invalid = old.clone();
        invalid["media"] = value;
        assert!(serde_json::from_value::<Command>(invalid).is_err());
    }
}

#[test]
fn media_permission_defaults_to_denied_for_old_snapshots() {
    let old = json!({"level":"read_only","thumbnails":false,"gps":true});
    let permission: PermissionSnapshot = serde_json::from_value(old).unwrap();
    assert!(!permission.sidecars);
    let mut enabled = permission;
    enabled.sidecars = true;
    assert_ne!(enabled, permission);
    assert_eq!(serde_json::to_value(enabled).unwrap()["sidecars"], true);
}

#[test]
fn item_metadata_additions_default_without_claiming_a_read() {
    let old = json!({
        "item":{"path":"C:/movie.mp4","subresource":null},"name":"movie.mp4","kind":"video",
        "size":{"status":"unavailable"},"modified":{"status":"unavailable"},
        "dimensions":{"status":"not_applicable"},"rating":0,"tags":{"status":"present","value":[]},
        "container_size":null,"container_modified":null,"container_tags":[],
        "exif":{"status":"not_applicable"},"generation":{"status":"not_applicable"},
        "ai_caption":{"status":"not_permitted"},"container_ai_caption":null,
        "transcript":{"status":"not_permitted"}
    });
    let item: ItemInfo = serde_json::from_value(old).unwrap();
    assert_eq!(item.media, InfoField::NotApplicable);
    assert_eq!(item.post, PostField::NotApplicable);
    assert_eq!(item.sidecar, SidecarField::NotPermitted);
}

#[test]
fn compact_media_is_optional_and_has_no_sensitive_or_long_text_columns() {
    let row = FolderItem {
        path: "C:/song.flac".into(),
        subresource: None,
        name: "song.flac".into(),
        kind: FolderKind::Audio,
        size: None,
        modified: None,
        rating: Some(0),
        tags: Some(vec![]),
        media: None,
    };
    let old = serde_json::to_value(&row).unwrap();
    assert!(old.get("media").is_none());
    assert_eq!(serde_json::from_value::<FolderItem>(old).unwrap(), row);
    let media = serde_json::to_value(FolderMediaInfo::default()).unwrap();
    for key in ["description", "chapters", "gps", "codec", "creation_time"] {
        assert!(media.get(key).is_none());
    }
    for state in [
        PostField::None,
        PostField::NotApplicable,
        PostField::Unavailable,
    ] {
        assert_eq!(
            serde_json::from_value::<PostField>(serde_json::to_value(&state).unwrap()).unwrap(),
            state
        );
    }
    for state in [
        SidecarField::None,
        SidecarField::NotApplicable,
        SidecarField::Unavailable,
        SidecarField::NotPermitted,
    ] {
        assert_eq!(
            serde_json::from_value::<SidecarField>(serde_json::to_value(&state).unwrap()).unwrap(),
            state
        );
    }
}
