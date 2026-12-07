//! Cover extraction never creates a WebView2 work directory or a PDF.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{Cursor, Write},
    process::Command,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mimageviewer-epub-pdf")
}
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut output);
        for (name, bytes) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    output.into_inner()
}
fn assert_json_success(input: &[u8]) -> serde_json::Value {
    let temp = tempfile::tempdir().unwrap();
    let input_path = temp.path().join("source.epub");
    fs::write(&input_path, input).unwrap();
    let output = Command::new(binary())
        .arg("cover")
        .arg(&input_path)
        .current_dir(temp.path())
        // A cover request must not initialize the conversion engine.
        .env("MIV_EPUB_PDF_TEST_PANIC", "after_user_data")
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    serde_json::from_str(&stdout).unwrap()
}
#[test]
fn cover_found_is_one_json_object_with_exact_bytes_and_zero_exit() {
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::new(64, 90))
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let image = image.into_inner();
    let opf = br#"<package><manifest><item id="cover" href="cover.png" media-type="image/png" properties="cover-image"/></manifest><spine><itemref idref="cover"/></spine></package>"#;
    let json = assert_json_success(&zip(&[
        (
            "META-INF/container.xml",
            br#"<container><rootfile full-path="content.opf"/></container>"#,
        ),
        ("content.opf", opf),
        ("cover.png", &image),
    ]));
    assert_eq!(json["status"], "found");
    assert_eq!(json["rule"], "cover_image");
    assert_eq!(json["member"], "cover.png");
    assert_eq!(json["media_type"], "image/png");
    assert_eq!(json["width"], 64);
    assert_eq!(json["height"], 90);
    assert_eq!(
        STANDARD
            .decode(json["bytes_base64"].as_str().unwrap())
            .unwrap(),
        image
    );
}
#[test]
fn cover_none_drm_and_invalid_have_zero_exit() {
    for (input, reason) in [
        (zip(&[("META-INF/rights.xml", b"")]), "drm"),
        (b"invalid ZIP".to_vec(), "invalid"),
        (zip(&[
            ("META-INF/container.xml", br#"<container><rootfile full-path="content.opf"/></container>"#),
            ("content.opf", br#"<package><manifest><item id="p" href="p.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="p"/></spine></package>"#),
            ("p.xhtml", b"<html><body>text</body></html>"),
        ]), "no_candidate"),
    ] {
        assert_eq!(assert_json_success(&input), serde_json::json!({"status":"none", "reason":reason}));
    }
}
#[test]
fn cover_missing_file_and_wrong_arguments_have_nonzero_exit() {
    let temp = tempfile::tempdir().unwrap();
    for args in [
        vec!["cover"],
        vec!["cover", "missing.epub"],
        vec!["cover", "missing.epub", "extra"],
    ] {
        let output = Command::new(binary())
            .args(args)
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}
