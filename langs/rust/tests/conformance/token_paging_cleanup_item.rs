//! COL-079..COL-081 stubs. The cleanup_item behavior lands in #1627 PR 1c; each
//! stub is ignored until then, so the IDs are catalogued without claiming a pass.

/// COL-079 — cleanup_item runs once for each displaced and each held item
#[test]
#[ignore = "COL-079 lands with the Rust cleanup_item implementation (#1627 PR 1c)"]
fn cleanup_item_runs_once_per_displaced_and_held_item() {}

/// COL-080 — cleanup_item runs once for each fetched item that is not committed
#[test]
#[ignore = "COL-080 lands with the Rust cleanup_item implementation (#1627 PR 1c)"]
fn cleanup_item_runs_once_per_uncommitted_fetched_item() {}

/// COL-081 — a failing cleanup_item skips no later cleanup
#[test]
#[ignore = "COL-081 lands with the Rust cleanup_item implementation (#1627 PR 1c)"]
fn failing_cleanup_item_skips_no_later_cleanup() {}
