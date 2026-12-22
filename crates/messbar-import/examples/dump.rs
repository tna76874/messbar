//! Project files (arguments) as JSON lines: `{"file": …, "project": …}`.

fn main() {
    for file in std::env::args().skip(1) {
        let line = match std::fs::read(&file)
            .map_err(|e| e.to_string())
            .and_then(|b| messbar_import::read(&b).map_err(|e| e.0))
        {
            Ok(p) => serde_json::json!({ "file": file, "project": p }),
            Err(e) => serde_json::json!({ "file": file, "error": e }),
        };
        println!("{line}");
    }
}
