//! Writes the generated OpenAPI document and TypeScript client.
//!
//! Usage:
//!   cargo run -p control-api --bin control-api-generate
//!   cargo run -p control-api --bin control-api-generate -- --check
use std::{env, fs, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let check = env::args().skip(1).any(|argument| argument == "--check");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("crates/control-api has a workspace parent")
        .to_owned();

    let mut openapi = serde_json::to_string_pretty(&control_api::openapi::document())
        .expect("control API document serializes");
    openapi.push('\n');
    let typescript = control_api::typescript::generate();

    let outputs = [
        (root.join("protocols/control/v2/openapi.json"), openapi),
        (root.join("apps/desktop/src/api/generated.ts"), typescript),
    ];

    let mut failed = false;
    for (path, contents) in outputs {
        if check {
            let current = fs::read_to_string(&path).unwrap_or_default();
            if current != contents {
                eprintln!("generated control contract is stale: {}", path.display());
                failed = true;
            }
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("generated output directory");
            }
            fs::write(&path, contents).expect("write generated contract");
            println!("wrote {}", path.display());
        }
    }
    if failed {
        eprintln!(
            "run `cargo run -p control-api --bin control-api-generate` and commit the result"
        );
        ExitCode::FAILURE
    } else if check {
        println!("generated control contract is up to date");
        ExitCode::SUCCESS
    } else {
        ExitCode::SUCCESS
    }
}
