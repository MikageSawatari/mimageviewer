use mimageviewer_agent_ipc as current;
use serde_json::json;
mod v9_wire;

#[test]
fn frozen_v9_hello_and_response_projection_remain_compatible_with_v10() {
    let request = v9_wire::Request {
        id: 1,
        command: v9_wire::Command::Hello {
            version: 9,
            client_name: "fixture".into(),
            client_version: "1".into(),
            request_kind: v9_wire::RequestKind::Tool,
        },
    };
    let mut bytes = Vec::new();
    v9_wire::write_frame(&mut bytes, &request).unwrap();
    assert_eq!(bytes, include_bytes!("v9_wire/hello.frame"));
    assert_eq!(v9_wire::AGENT_PROTOCOL_VERSION, 9);
    assert_eq!(current::AGENT_PROTOCOL_VERSION, 10);
    assert_eq!(current::MIN_ADAPTER_PROTOCOL_VERSION, 3);
    assert!(current::supports_adapter_version(9));
    let parsed: current::Request = current::read_frame(&mut bytes.as_slice()).unwrap().unwrap();
    assert!(matches!(
        parsed.command,
        current::Command::Hello { version: 9, .. }
    ));
    for (name, payload) in [
        (
            "miv_status",
            json!({"type":"status","data":{"app_version":"fixture","search_scope":[],"search_scope_truncated":false,"permission":{"level":"read_only","thumbnails":false,"gps":false,"sidecars":true,"ai_captions":false,"transcripts":false,"current_view":true,"settings":true,"future":true},"fts_ready":false,"remote_active":false,"future":true}}),
        ),
        (
            "get_settings",
            json!({"type":"settings","data":{"items":[{"key":"fullscreen_wheel_action","label":"wheel","value":"Zoom","overridden_by_favorite":false,"choices":null,"future":true}],"page":1,"pages":1,"more":false,"future":true}}),
        ),
        (
            "get_operations",
            json!({"type":"operations","data":{"items":[{"slot":"gesture.image","label":"gestures","value":[],"value_label":[],"default":[],"future":true}],"page":1,"pages":1,"future":true}}),
        ),
        (
            "set_operations",
            json!({"type":"operations_write","data":{"changed":[{"name":"FsCopyImage","label":"copy","before":null,"after":["Ctrl+C"],"future":true}],"unchanged":[],"conflicts":[],"future":true}}),
        ),
        (
            "stack_script",
            json!({"type":"stack_script","data":{"source":"fn group(x) { x }","sha256":"a".repeat(64),"builtin":true,"enabled":false,"part":1,"parts":1,"message":"fixture","future":true}}),
        ),
        (
            "stack_script",
            json!({"type":"stack_script","data":{"sha256":"b".repeat(64),"enabled":true,"before_lines":2,"after_lines":3,"message":"fixture","future":true}}),
        ),
        (
            "operation_script",
            json!({"type":"operation_script","data":{"source":"fn slots() { [()] }","sha256":"c".repeat(64),"builtin":true,"enabled_at_admission":true,"load_state_at_admission":"ready","failure_reason_at_admission":null,"part":1,"parts":1,"message":"fixture","future":true}}),
        ),
        (
            "operation_script",
            json!({"type":"operation_script","data":{"sha256":"d".repeat(64),"enabled_at_admission":true,"load_state_at_admission":"failed","failure_reason_at_admission":"line 2","before_lines":2,"after_lines":3,"message":"fixture","future":true}}),
        ),
        (
            "sound_chain",
            json!({"type":"sound_chain","data":{"Ok":{"outcome":{"status":"locked","lock":"fixture","revision":"1","future":true},"persistence_warning":null,"future":true}}}),
        ),
    ] {
        let mut bytes = Vec::new();
        current::write_frame(&mut bytes, &json!({"id":2,"result":{"Ok":payload}})).unwrap();
        let response: v9_wire::Response =
            v9_wire::read_frame(&mut bytes.as_slice()).unwrap().unwrap();
        let result = v9_wire::output::tool_result(name, response.result);
        assert_eq!(result["isError"], false, "{name}: {result}");
        let body = &result["structuredContent"];
        assert!(!body.to_string().contains("future"));
        if name == "miv_status" {
            assert!(body["permission"].get("sidecars").is_none());
        }
        let tools = v9_wire::schema::tools();
        assert!(v9_wire::schema_check::accepts_schema(
            &tools.iter().find(|tool| tool["name"] == name).unwrap()["outputSchema"],
            body
        ));
        assert!(v9_wire::mcp_content_chars(body).unwrap() <= v9_wire::MAX_PAGE_CHARS);
        assert!(
            json!({"jsonrpc":"2.0","id":"\0".repeat(256),"result":result})
                .to_string()
                .chars()
                .count()
                <= v9_wire::MAX_MCP_RESPONSE_CHARS
        );
    }
}

#[test]
fn frozen_v9_folder_request_and_output_ignore_media_additions() {
    let old_json = json!({"id":7,"command":{"type":"list_folder","path":"C:/movies","subresource":null,"limit":100,"cursor":null}});
    let old: v9_wire::Request = serde_json::from_value(old_json).unwrap();
    let mut frame = vec![];
    v9_wire::write_frame(&mut frame, &old).unwrap();
    let new: current::Request = current::read_frame(&mut frame.as_slice()).unwrap().unwrap();
    assert!(matches!(
        new.command,
        current::Command::ListFolder { media: false, .. }
    ));
    let roundtrip: v9_wire::Request =
        serde_json::from_value(serde_json::to_value(new).unwrap()).unwrap();
    assert_eq!(roundtrip, old);

    let row = json!({"path":"C:/movies/a.mp4","subresource":null,"name":"a.mp4","kind":"video","size":10,"modified":null,"rating":0,"tags":[],"media":{"status":"present","value":{"title":"new metadata"}}});
    let response: v9_wire::Response = serde_json::from_value(json!({"id":7,"result":{"Ok":{"type":"folder","data":{"items":[row],"cursor":null,"truncated":false,"book_composition_applied":false}}}})).unwrap();
    let result = v9_wire::output::tool_result("list_folder", response.result);
    assert_eq!(result["isError"], false);
    assert!(
        result["structuredContent"]["items"][0]
            .get("media")
            .is_none()
    );
    let tool = v9_wire::schema::tools()
        .into_iter()
        .find(|tool| tool["name"] == "list_folder")
        .unwrap();
    assert!(tool["inputSchema"]["properties"].get("media").is_none());
    assert!(v9_wire::schema_check::accepts_schema(
        &tool["outputSchema"],
        &result["structuredContent"]
    ));
    assert_eq!(v9_wire::schema::tools().len(), 32);
    assert_eq!(current::MAX_FRAME_BYTES, v9_wire::MAX_FRAME_BYTES);
    assert_eq!(current::MAX_PAGE_CHARS, v9_wire::MAX_PAGE_CHARS);
    assert_eq!(current::MAX_ITEM_CHARS, v9_wire::MAX_ITEM_CHARS);
}

#[test]
fn frozen_v9_item_info_discards_all_three_new_sections() {
    let row = json!({
        "item":{"path":"C:/movie.mp4","subresource":null},"name":"movie.mp4","kind":"video",
        "size":{"status":"present","value":10},"modified":{"status":"unavailable"},
        "dimensions":{"status":"present","value":{"width":1920,"height":1080,"unit":"pixels"}},
        "rating":0,"tags":{"status":"present","value":[]},"container_size":null,"container_modified":null,"container_tags":[],
        "exif":{"status":"not_applicable"},"generation":{"status":"not_applicable"},
        "ai_caption":{"status":"not_permitted"},"auto_tags":{"status":"not_permitted"},"container_ai_caption":null,"transcript":{"status":"not_permitted"},
        "media":{"status":"present","value":{"title":"new title"}},"post":{"status":"none"},"sidecar":{"status":"not_permitted"}
    });
    let response: v9_wire::Response = serde_json::from_value(json!({"id":7,"result":{"Ok":{"type":"info","data":{"items":[row],"cursor":null,"truncated":false}}}})).unwrap();
    let result = v9_wire::output::tool_result("get_item_info", response.result);
    assert_eq!(result["isError"], false);
    let item = &result["structuredContent"]["items"][0];
    for key in ["media", "post", "sidecar"] {
        assert!(item.get(key).is_none());
    }
    let tool = v9_wire::schema::tools()
        .into_iter()
        .find(|tool| tool["name"] == "get_item_info")
        .unwrap();
    assert!(v9_wire::schema_check::accepts_schema(
        &tool["outputSchema"],
        &result["structuredContent"]
    ));
    assert_eq!(item["dimensions"]["value"]["width"], 1920);
}
