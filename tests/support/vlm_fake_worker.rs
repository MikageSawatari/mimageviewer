//! A dependency-free pipe peer, compiled by the client tests with rustc.
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

const LIMIT: usize = 16 * 1024 * 1024;

fn frame(input: &mut impl Read) -> io::Result<(String, Vec<u8>)> {
    let mut prefix = [0; 4];
    input.read_exact(&mut prefix)?;
    let size = u32::from_le_bytes(prefix) as usize;
    assert!((4..=LIMIT).contains(&size));
    let mut body = vec![0; size];
    input.read_exact(&mut body)?;
    let json_size = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    assert!(json_size > 0 && json_size <= size - 4);
    Ok((
        String::from_utf8(body[4..4 + json_size].to_vec()).unwrap(),
        body[4 + json_size..].to_vec(),
    ))
}

fn send(output: &mut impl Write, json: &str, bytes: &[u8]) {
    output
        .write_all(&((4 + json.len() + bytes.len()) as u32).to_le_bytes())
        .unwrap();
    output
        .write_all(&(json.len() as u32).to_le_bytes())
        .unwrap();
    output.write_all(json.as_bytes()).unwrap();
    output.write_all(bytes).unwrap();
    output.flush().unwrap();
}

fn field<'a>(json: &'a str, name: &str) -> &'a str {
    let key = format!("\"{name}\"");
    json[json.find(&key).unwrap() + key.len()..]
        .trim_start()
        .strip_prefix(':')
        .unwrap()
        .trim_start()
}

fn integer(json: &str, name: &str) -> u64 {
    field(json, name)
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn quote_json(value: &str) -> String {
    let mut result = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            character if character <= '\u{1f}' => {
                result.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => result.push(character),
        }
    }
    result.push('"');
    result
}

fn stall() -> ! {
    loop {
        std::thread::park();
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--asr-serve") {
        return asr(&args);
    }
    if args.iter().any(|arg| arg == "--list-devices") {
        let executable = PathBuf::from(&args[0]);
        let name = executable.file_stem().unwrap().to_string_lossy();
        if name.contains("stall") {
            stall();
        }
        if name.contains("nonzero") {
            std::process::exit(1);
        }
        if name.contains("malformed") {
            println!("invalid inventory");
            return;
        }
        println!(
            r#"{{"dxgi":[{{"name":"fake GPU","luid":"00000000:00000001","dedicated_bytes":8589934592,"software":false}}],"vulkan":[{{"luid":"00000000:00000001","luid_valid":true,"mapping":"pci-id"}}]}}"#
        );
        return;
    }
    let chat = args.iter().any(|arg| arg == "--chat-serve");
    assert!(chat || args.iter().any(|arg| arg == "--serve"));
    let option = |name: &str| {
        args.windows(2)
            .find(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
    };
    let mode = option("--fake-mode").unwrap_or_else(|| "ok".into());
    let notify = option("--notify").map(PathBuf::from);
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut captions = 0;
    while let Ok((json, rgb)) = frame(&mut input) {
        let kind = field(&json, "type");
        if kind.starts_with("\"hello\"") {
            assert!(rgb.is_empty());
            if let Some(path) = &notify {
                std::fs::write(path, b"hello").unwrap();
            }
            if mode == "stall-hello" {
                stall();
            }
            let version = if mode == "hello-version" { 999 } else if chat { 1 } else { 2 };
            let prompt = if mode == "hello-prompt" { "999" } else { "1" };
            let role = if chat { if mode == "hello-role" { ",\"role\":\"asr\"" } else { ",\"role\":\"chat\"" } } else { "" };
            let prompt_field = if mode == "hello-missing-prompt" {
                String::new()
            } else {
                format!(",\"prompt_version\":{prompt}")
            };
            send(
                &mut output,
                &format!(
                    "{{\"type\":\"hello\",\"protocol_version\":{version},\"source_identity\":\"fake-worker-v1\"{prompt_field}{role}}}"
                ),
                &[],
            );
        } else if kind.starts_with("\"load\"") {
            assert!(rgb.is_empty());
            assert!(integer(&json, "cpu_threads") > 0);
            if let Some(path) = &notify {
                std::fs::write(path, b"load").unwrap();
            }
            match mode.as_str() {
                "stall-load" => stall(),
                "disconnect-load" => return,
                "fatal-load" => {
                    send(
                        &mut output,
                        r#"{"type":"load","status":"fatal","error":"synthetic fatal load"}"#,
                        &[],
                    );
                    return;
                }
                _ => {}
            }
            let luid = if mode == "wrong-loaded-device" {
                "00000000:00000002"
            } else {
                "00000000:00000001"
            };
            send(
                &mut output,
                &format!(
                    r#"{{"type":"load","status":"ok","model_load_s":0.125,"device":{{"luid":"{luid}","name":"fake GPU","physical_index":0,"dxgi":{{"name":"fake GPU","luid":"{luid}","dedicated_bytes":8589934592,"software":false}}}}}}"#
                ),
                &[],
            );
            if mode == "stall-read" {
                stall();
            }
        } else if kind.starts_with("\"complete\"") {
            captions += 1;
            if mode == "stall-complete" || (mode == "stall-second-complete" && captions == 2) { stall(); }
            if mode == "disconnect-complete" { return; }
            if mode == "exit-complete" { std::process::exit(42); }
            let seq = integer(&json,"seq") + u64::from(mode == "wrong-seq");
            let requested = if field(&json,"kind").starts_with("\"terms\"") { "terms" } else { "answer" };
            let kind = if mode == "wrong-kind" { "other" } else { requested };
            let response_type = if mode == "wrong-type" { "caption" } else { "complete" };
            let status = match mode.as_str() { "fatal" => "fatal", "truncated" => "truncated", "input_too_long" => "input_too_long", _ => "ok" };
            let text = if mode == "bad-json" { "bad" } else if requested == "terms" { "[\"help\"]" } else { r#"{"found":true,"answer":"answer","cited":[1]}"# };
            send(&mut output, &format!(r#"{{"type":"{response_type}","seq":{seq},"kind":"{kind}","status":"{status}","error":"WORKER_DETAIL_PRIVATE_MARKER","text":{},"prompt_tokens":12,"generated_tokens":8,"wall_s":0.1}}"#, quote_json(text)), &[]);
        } else if kind.starts_with("\"caption\"") {
            let id = integer(&json, "request_id");
            let width = integer(&json, "width");
            let height = integer(&json, "height");
            assert_eq!(rgb.len() as u64, width * height * 3);
            captions += 1;
            if let Some(path) = &notify {
                std::fs::write(path, b"caption").unwrap();
            }
            match mode.as_str() {
                "stall-caption" => stall(),
                "disconnect" => return,
                "fatal" => {
                    send(
                        &mut output,
                        &format!(
                            "{{\"type\":\"caption\",\"request_id\":{id},\"status\":\"fatal\",\"error\":\"synthetic fatal caption\"}}"
                        ),
                        &[],
                    );
                    return;
                }
                "malformed-json" => {
                    send(&mut output, "{", &[]);
                    continue;
                }
                "oversized-frame" => {
                    output
                        .write_all(&((LIMIT + 1) as u32).to_le_bytes())
                        .unwrap();
                    output.flush().unwrap();
                    stall();
                }
                "invalid-json-length" => {
                    output.write_all(&4u32.to_le_bytes()).unwrap();
                    output.write_all(&1u32.to_le_bytes()).unwrap();
                    output.flush().unwrap();
                    stall();
                }
                "truncated-frame" => {
                    output.write_all(&100u32.to_le_bytes()).unwrap();
                    output.write_all(b"x").unwrap();
                    output.flush().unwrap();
                    return;
                }
                "image-failure-once" if captions == 1 => {
                    send(
                        &mut output,
                        &format!(
                            "{{\"type\":\"caption\",\"request_id\":{id},\"status\":\"image_failure\",\"error\":\"synthetic bad image\"}}"
                        ),
                        &[],
                    );
                    continue;
                }
                "delayed-captions" => std::thread::sleep(Duration::from_millis(150)),
                _ => {}
            }
            let id = if mode == "mismatch-id" { id + 1 } else { id };
            let kind = if mode == "unknown-type" {
                "unknown"
            } else {
                "caption"
            };
            let status = if mode == "unknown-status" {
                "unknown"
            } else {
                "ok"
            };
            let hex: String = if mode == "invalid-caption-once" && captions == 1 {
                "画".repeat(401)
            } else {
                rgb.iter()
                    .take(64)
                    .map(|byte| format!("{byte:02x}"))
                    .collect()
            };
            let content = if mode == "incomplete-content-once" && captions == 1 {
                "{".into()
            } else if mode == "mismatched-content-once" && captions == 1 {
                r#"{"caption":"other","text":"","keywords":["binary"]}"#.into()
            } else {
                format!(r#"{{"caption":"{hex}","text":"","keywords":["binary"]}}"#)
            };
            let reason = if mode == "length-finish-once" && captions == 1 {
                "length"
            } else {
                "stop"
            };
            let response = format!(
                "{{\"type\":\"{kind}\",\"request_id\":{id},\"status\":\"{status}\",\"content\":{},\"finish_reason\":\"{reason}\",\"caption\":\"{hex}\",\"text\":\"\",\"keywords\":[\"binary\"],\"validation\":{{\"encoding_valid\":true,\"ended_on_eog\":true,\"json_complete\":true,\"field_types\":true,\"limits\":true,\"token_limit\":true,\"ok\":true}},\"generated_tokens\":7,\"wall_s\":0.01}}",
                quote_json(&content)
            );
            let extra: &[u8] = if mode == "unexpected-rgb" { &[1] } else { &[] };
            send(&mut output, &response, extra);
        } else if kind.starts_with("\"shutdown\"") {
            return;
        } else {
            panic!("unexpected request type");
        }
    }
}

// ASR も同じ依存なし peer を使い、テスト中の compiler 起動を共用する。
fn asr(args: &[String]) {
    let mode = args.windows(2).find(|p| p[0] == "--fake-mode").map(|p| p[1].as_str()).unwrap_or("ok");
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut total = 0usize;
    while let Ok((json, bytes)) = frame(&mut input) {
        let kind = field(&json, "type");
        if kind.starts_with("\"hello\"") {
            send(&mut output, &format!("{{\"type\":\"hello\",\"role\":\"asr\",\"protocol_version\":1,\"settings_version\":1,\"source_identity\":\"{}\"}}", "a".repeat(64)), &[]);
        } else if kind.starts_with("\"load\"") {
            assert!(field(&json,"device_luid").starts_with("\"00000000:00000001\""));
            assert!(!json.contains("\"device_index\""));
            let luid = if mode == "wrong-loaded-luid" { "00000000:00000002" } else { "00000000:00000001" };
            let index = if mode == "load-reordered-gpu" { 7 } else { 0 };
            send(&mut output, &format!(r#"{{"type":"load","status":"ok","model_load_s":0.1,"cpu_threads":8,"device":{{"luid":"{luid}","name":"fake","physical_index":{index},"dxgi":{{"name":"fake","luid":"{luid}","dedicated_bytes":0,"software":false}}}}}}"#), &[]);
            if mode == "stall-write" { stall(); }
        } else if kind.starts_with("\"begin\"") {
            total = 0;
            let id = integer(&json, "request_id") + u64::from(mode == "wrong-begin-id");
            send(&mut output, &format!("{{\"type\":\"begin\",\"request_id\":{id},\"status\":\"ok\"}}"), &[]);
            if mode == "stall-read" { stall(); }
        } else if kind.starts_with("\"pcm\"") {
            assert!(!bytes.is_empty() && bytes.len() % 2 == 0);
            total += bytes.len();
        } else if kind.starts_with("\"end\"") {
            let id = integer(&json, "request_id");
            let duration = total / 32;
            if mode == "legacy-item-failure" {
                send(&mut output, &format!("{{\"type\":\"end\",\"request_id\":{id},\"status\":\"item_failure\",\"code\":\"invalid_utf8\",\"error\":\"old protocol\",\"duration_ms\":{duration}}}"), &[]);
                continue;
            }
            if mode == "fatal-exit" {
                send(&mut output, &format!("{{\"type\":\"error\",\"request_id\":{id},\"status\":\"fatal\",\"code\":\"inference\",\"error\":\"synthetic failure\"}}"), &[]);
                return;
            }
            if mode == "invalid-utf8" || mode == "invalid-utf8-exit" {
                let mut body = format!("{{\"type\":\"window\",\"request_id\":{id},\"text\":\"").into_bytes();
                body.push(0xff);
                body.extend_from_slice(b"\"}");
                output.write_all(&((4 + body.len()) as u32).to_le_bytes()).unwrap();
                output.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
                output.write_all(&body).unwrap();
                output.flush().unwrap();
                if mode == "invalid-utf8-exit" { return; }
                stall();
            }
            let end = if mode == "backwards" { 0 } else { duration };
            let repaired = matches!(mode,"repair-counts" | "wrong-total" | "invalid-counts");
            let discarded_bytes = if repaired {2} else {0};
            let discarded_fragments = if mode == "invalid-counts" {3} else if repaired {1} else {0};
            send(&mut output, &format!("{{\"type\":\"progress\",\"request_id\":{id},\"processed_ms\":{duration}}}"), &[]);
            send(&mut output, &format!("{{\"type\":\"window\",\"request_id\":{id},\"start_ms\":0,\"read_end_ms\":{duration},\"join_ms\":{duration},\"final\":true,\"utf8_discarded_bytes\":{discarded_bytes},\"utf8_discarded_fragments\":{discarded_fragments},\"segments\":[{{\"start_ms\":1,\"end_ms\":{end},\"text\":\"日本語\"}}]}}"), &[]);
            let total_bytes = discarded_bytes + usize::from(mode == "wrong-total");
            let duration = duration + usize::from(mode == "wrong-end-duration");
            send(&mut output, &format!("{{\"type\":\"end\",\"request_id\":{id},\"status\":\"ok\",\"duration_ms\":{duration},\"utf8_discarded_bytes\":{total_bytes},\"utf8_discarded_fragments\":{discarded_fragments}}}"), &[]);
        }
    }
}
