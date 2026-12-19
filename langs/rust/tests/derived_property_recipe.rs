//! Recipe test for many typed sources (ADR-0357). No conformance ID.

use vmx::{DerivedProperty, ValueStream};

#[test]
fn six_sources_nest_two_typed_factories() {
    // docs-snippet:start derived-six-sources
    let name = ValueStream::new(String::from("ada"));
    let count = ValueStream::new(1_i64);
    let tags = ValueStream::new(Vec::from([String::from("x")]));
    let pinned = ValueStream::new(false);
    let year = ValueStream::new(2026_u32);
    let id = ValueStream::new(7_u32);
    let head = DerivedProperty::from_four(
        name.clone(),
        count.clone(),
        tags.clone(),
        pinned.clone(),
        |name, count, tags, pinned| (name, count, tags, pinned),
    );
    let summary = DerivedProperty::from_three(
        head.value_changes(),
        year.clone(),
        id.clone(),
        |(name, count, tags, pinned), year, id| {
            format!(
                "{}:{}:{}:{}:{}:{}",
                name.to_uppercase(),
                count + 1,
                tags.join(","),
                pinned,
                year,
                id
            )
        },
    );
    // docs-snippet:end derived-six-sources

    assert_eq!(summary.value(), "ADA:2:x:false:2026:7");
    count.send(2);
    assert_eq!(summary.value(), "ADA:3:x:false:2026:7");
    id.send(8);
    assert_eq!(summary.value(), "ADA:3:x:false:2026:8");
    summary.dispose();
    head.dispose();
}
