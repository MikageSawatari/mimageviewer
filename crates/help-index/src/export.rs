//! Export directly from the extractor, never parse generated Rust.
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: export-help-index MANUAL_DIRECTORY OUTPUT_JSON".into());
    }
    let pages = help_index::build::load_manual(std::path::Path::new(&args[0]))?;
    let json = help_index::build::export_json(&pages)?;
    std::fs::write(&args[1], json).map_err(|e| e.to_string())
}
