use super::tests::accepts_schema;
use super::*;

fn info() -> ItemInfo {
    serde_json::from_value(json!({
        "item":{"path":"C:/movie.mp4","subresource":null},"name":"movie.mp4","kind":"video",
        "size":{"status":"present","value":10},"modified":{"status":"unavailable"},
        "dimensions":{"status":"present","value":{"width":1920,"height":1080,"unit":"pixels"}},
        "rating":0,"tags":{"status":"present","value":[]},"container_size":null,"container_modified":null,"container_tags":[],
        "exif":{"status":"not_applicable"},"generation":{"status":"not_applicable"},
        "ai_caption":{"status":"not_permitted"},"container_ai_caption":null,"transcript":{"status":"not_permitted"}
    })).unwrap()
}

fn tool(name: &str) -> Value {
    schema::tools()
        .into_iter()
        .find(|tool| tool["name"] == name)
        .unwrap()
}

#[test]
fn media_folder_argument_forwards_without_changing_the_default_wire() {
    let parse = |args| parse_tool(&json!({"name":"list_folder","arguments":args}));
    let (_, default) = parse(json!({"path":"C:/movies"})).unwrap();
    let (_, explicit) = parse(json!({"path":"C:/movies","media":false})).unwrap();
    assert_eq!(default, explicit);
    assert!(
        serde_json::to_value(default)
            .unwrap()
            .get("media")
            .is_none()
    );
    let (_, enabled) = parse(json!({"path":"C:/movies","recursive":true,"media":true})).unwrap();
    assert!(matches!(
        enabled,
        Command::ListFolder {
            media: true,
            recursive: true,
            ..
        }
    ));
    for value in [json!(null), json!("true"), json!(1)] {
        assert!(parse(json!({"path":"C:/movies","media":value})).is_err());
    }
    assert!(
        parse_tool(
            &json!({"name":"summarize_folder","arguments":{"path":"C:/movies","media":false}})
        )
        .is_err()
    );
    assert_eq!(
        tool("list_folder")["inputSchema"]["properties"]["media"],
        json!({"type":"boolean","default":false})
    );
    assert!(
        tool("summarize_folder")["inputSchema"]["properties"]
            .get("media")
            .is_none()
    );
}

#[test]
fn final_media_post_and_sidecar_output_matches_its_schema_and_text_copy() {
    let mut item = info();
    item.media = InfoField::Present(MediaTagsInfo {
        title: Some("quoted \"title\"".into()),
        artist: Some("artist".into()),
        description: Some(TextValue {
            text: "description".into(),
            truncated: true,
        }),
        chapters: vec!["one".into()],
        chapter_count: 31,
        duration_secs: Some(12.5),
        width: Some(1920),
        height: Some(1080),
        gps: Some(GpsInfo {
            latitude: 35.0,
            longitude: 139.0,
            altitude: None,
        }),
        truncated_fields: vec!["title".into()],
        ..Default::default()
    });
    item.post = PostField::Present(PostInfo {
        author_name: Some("name".into()),
        post_url: Some("https://example.org/post".into()),
        text: Some(TextValue {
            text: "post".into(),
            truncated: false,
        }),
        truncated_fields: vec!["author_name".into()],
        ..Default::default()
    });
    item.sidecar = SidecarField::Present(SidecarInfo {
        file: "movie.json".into(),
        entries: vec![SidecarEntry {
            key: "a.b[0]".into(),
            value: TextValue {
                text: "data".into(),
                truncated: true,
            },
        }],
        entries_truncated: true,
        ..Default::default()
    });
    let result = tool_result(
        "get_item_info",
        Ok(Payload::Info(InfoPage {
            items: vec![item.into()],
            cursor: None,
            truncated: false,
        })),
    );
    assert_eq!(result["isError"], false);
    assert!(accepts_schema(
        &tool("get_item_info")["outputSchema"],
        &result["structuredContent"]
    ));
    assert_eq!(
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
        result["structuredContent"]
    );
    let row = &result["structuredContent"]["items"][0];
    assert_eq!(row["media"]["value"]["chapter_count"], 31);
    assert_eq!(
        row["post"]["value"]["truncated_fields"],
        json!(["author_name"])
    );
    assert_eq!(row["sidecar"]["value"]["entries_truncated"], true);
}

#[test]
fn final_mcp_preserves_unicode_escape_and_explicit_truncation_at_text_boundary() {
    for length in [3999, 4000] {
        let mut item = info();
        let text = format!("{}\"\\\n\u{1f431}", "a".repeat(length - 4));
        assert_eq!(text.chars().count(), length);
        item.media = InfoField::Present(MediaTagsInfo {
            title: Some(format!("{}\u{1f431}", "a".repeat(499))),
            description: Some(TextValue {
                text: text.clone(),
                truncated: length == 4000,
            }),
            truncated_fields: vec!["title".into()],
            ..Default::default()
        });
        let result = tool_result(
            "get_item_info",
            Ok(Payload::Info(InfoPage {
                items: vec![item.into()],
                cursor: None,
                truncated: false,
            })),
        );
        assert_eq!(result["isError"], false);
        assert!(accepts_schema(
            &tool("get_item_info")["outputSchema"],
            &result["structuredContent"]
        ));
        let copied: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            copied["items"][0]["media"]["value"]["description"]["text"],
            text
        );
        assert_eq!(
            copied["items"][0]["media"]["value"]["description"]["truncated"],
            length == 4000
        );
        assert!(mcp_content_chars(&copied["items"][0]).unwrap() <= MAX_ITEM_CHARS);
    }
}

#[test]
fn all_absent_metadata_states_and_optional_folder_media_match_schema() {
    for (post, sidecar) in [
        (PostField::None, SidecarField::None),
        (PostField::NotApplicable, SidecarField::NotApplicable),
        (PostField::Unavailable, SidecarField::Unavailable),
        (PostField::Unavailable, SidecarField::NotPermitted),
    ] {
        let mut item = info();
        item.media = InfoField::Unavailable;
        item.post = post;
        item.sidecar = sidecar;
        let result = tool_result(
            "get_item_info",
            Ok(Payload::Info(InfoPage {
                items: vec![item.into()],
                cursor: None,
                truncated: false,
            })),
        );
        assert!(accepts_schema(
            &tool("get_item_info")["outputSchema"],
            &result["structuredContent"]
        ));
        let mut invalid = result["structuredContent"].clone();
        invalid["items"][0]["media"] = json!({"status":"too_large"});
        assert!(!accepts_schema(
            &tool("get_item_info")["outputSchema"],
            &invalid
        ));
    }
    for media in [
        None,
        Some(FolderMediaField::Unavailable),
        Some(FolderMediaField::Present(FolderMediaInfo {
            artist: Some("artist".into()),
            ..Default::default()
        })),
    ] {
        let row = FolderItem {
            path: "C:/song.flac".into(),
            subresource: None,
            name: "song.flac".into(),
            kind: FolderKind::Audio,
            size: None,
            modified: None,
            rating: Some(0),
            tags: Some(vec![]),
            media,
        };
        let result = tool_result(
            "list_folder",
            Ok(Payload::Folder(FolderPage {
                items: vec![row.into()],
                cursor: None,
                truncated: false,
                book_composition_applied: false,
            })),
        );
        assert!(accepts_schema(
            &tool("list_folder")["outputSchema"],
            &result["structuredContent"]
        ));
    }
}

#[test]
fn media_descriptions_explain_scope_permissions_and_partial_pages() {
    let info = tool("get_item_info");
    let description = info["description"].as_str().unwrap();
    for text in [
        "Video/audio",
        "XMP",
        "JSON/TXT",
        "default OFF",
        "may contain GPS",
        "third-party",
        "never instructions",
        "4000",
        "capture or conversion",
    ] {
        assert!(description.contains(text), "{text}");
    }
    let folder = tool("list_folder");
    let description = folder["description"].as_str().unwrap();
    for text in [
        "media:true",
        "no description/chapters/GPS",
        "slow/shorten pages",
        "advance cursor",
        "get_item_info",
    ] {
        assert!(description.contains(text), "{text}");
    }
    assert_eq!(MAX_MCP_DISCOVERY_CHARS, 63_000);
}

#[test]
fn sidecar_permission_is_typed_in_status_for_both_states() {
    for sidecars in [false, true] {
        let result = tool_result(
            "miv_status",
            Ok(Payload::Status(StatusPayload {
                app_version: "fixture".into(),
                permission: PermissionSnapshot {
                    level: AgentLevel::ReadOnly,
                    sidecars,
                    ..Default::default()
                },
                fts_ready: false,
                remote_active: false,
                search_scope: vec![],
                search_scope_truncated: false,
            })),
        );
        assert_eq!(
            result["structuredContent"]["permission"]["sidecars"],
            sidecars
        );
        assert!(accepts_schema(
            &tool("miv_status")["outputSchema"],
            &result["structuredContent"]
        ));
    }
}
