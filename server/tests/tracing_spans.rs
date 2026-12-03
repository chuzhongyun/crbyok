//! Pins the structured spans the plan requires around the hot paths.
//!
//! The spans are a Stage 0 deliverable, not decoration: later stages are
//! allowed to change the implementation only against measurements these spans
//! produce. A span silently disappearing would make a later "no regression"
//! claim unfalsifiable, so the source text is checked directly.
//!
//! This reads its own crate sources, so it only runs when the workspace is
//! present (always true for `cargo test` in the repository).

use std::path::{Path, PathBuf};

fn server_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn read(relative: &str) -> String {
    let path = server_src().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// Each entry is (file, span name). The span name is what a trace query and
/// the plan's measurement list refer to, so it must stay stable.
const REQUIRED_SPANS: &[(&str, &str)] = &[
    ("app.rs", "app.startup"),
    ("api/cursor/bidi.rs", "cursor.bidi.decode"),
    ("cursor/checkpoint/recovery.rs", "checkpoint.history_load"),
    ("storage/runs.rs", "store.claim"),
    ("storage/checkpoints.rs", "store.checkpoint_append"),
    ("cursor/services/blob_sync.rs", "blob.ack"),
    ("provider/attempt.rs", "provider.attempt"),
    ("run/engine.rs", "run"),
];

#[test]
fn every_required_span_is_present_with_its_stable_name() {
    for (file, span) in REQUIRED_SPANS {
        let source = read(file);
        assert!(
            source.contains("tracing::instrument"),
            "{file} no longer instruments anything"
        );
        let expected = format!("name = \"{span}\"");
        assert!(
            source.contains(&expected),
            "{file} is missing {expected}; span names are a metrics contract"
        );
    }
}

#[test]
fn spans_never_carry_prompt_identity_hashes() {
    // The plan forbids raw prompts, secrets, full IDs and object hashes as
    // metric labels. Blob ids are content hashes and must stay out of fields.
    let blob_sync = read("cursor/services/blob_sync.rs");
    let start = blob_sync
        .find("name = \"blob.ack\"")
        .expect("blob.ack span must exist");
    let attributes = &blob_sync[start..blob_sync.len().min(start + 400)];
    let fields = attributes
        .split("fields(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("blob.ack must declare fields");
    assert!(
        !fields.contains("blob_id") && !fields.contains("hash"),
        "blob object hashes must not be metric labels: {fields}"
    );
}

#[test]
fn the_run_engine_span_skips_prompt_content() {
    let engine = read("run/engine.rs");
    let start = engine.find("#[tracing::instrument").expect("run span");
    let header = &engine[start..engine.len().min(start + 300)];
    assert!(
        header.contains("skip_all"),
        "the Run span must skip_all so no prepared prompt is recorded: {header}"
    );
}
