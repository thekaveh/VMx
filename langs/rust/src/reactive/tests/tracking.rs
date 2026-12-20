//! Tracking (R5), reads after disposal (R5.6) and per-thread frames (R18.7):
//! the prototype's `tracking` file and the TypeScript tracking cases.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::support::{
    frame_sources, frame_versions, observers, serial, sources, Log, Names, TestVm,
};
use crate::reactive::{untracked, Derived, ReactiveError, Source};
use crate::{lock, MessageHub};

#[test]
fn each_run_replaces_the_dependency_set_and_records_the_versions_it_read() {
    // R5.1, R5.2
    let _serial = serial();
    let vm = TestVm::new("frame");
    let flag = vm.state("flag", true);
    let a = vm.state("a", 1);
    let b = vm.state("b", 2);
    let seen = Log::<i32>::default();
    let effect = vm.effect(with!(flag, a, b, seen => move || {
        seen.push(if flag.get() { a.get() } else { b.get() });
    }));

    effect.start().unwrap();
    assert_eq!(frame_sources(&effect), ["flag", "a"]);
    assert_eq!(
        frame_versions(&effect),
        [flag.node.version(), a.node.version()]
    );

    flag.set(false).unwrap();
    assert_eq!(seen.take(), [1, 2]);
    assert_eq!(frame_sources(&effect), ["flag", "b"]);
    assert_eq!(observers(&a.node), 0);
    assert!(lock(&b.node.data).observers.contains_key(&effect.index));
}

#[test]
fn a_callback_option_and_a_sibling_state_belong_to_the_running_frame() {
    // R5.3
    let _serial = serial();
    let owner = TestVm::new("owner");
    let sibling = TestVm::new("sibling");
    let label = owner.state("label", "a");
    let value = sibling.state("value", 1);
    let option: Arc<dyn Fn() -> &'static str + Send + Sync> =
        with!(label => Arc::new(move || label.get()));
    let seen = Log::new();
    let effect = owner.effect(with!(option, value, seen => move || {
        seen.push(format!("{}/{}", option(), value.get()));
    }));

    effect.start().unwrap();
    assert_eq!(frame_sources(&effect), ["label", "value"]);
    assert_eq!(seen.take(), ["a/1"]);
}

#[test]
fn a_read_of_an_activated_computed_records_one_edge_to_the_computed_with_its_version() {
    // R5.4
    let _serial = serial();
    let vm = TestVm::new("computed");
    let x = vm.state("x", 1);
    let double = vm.computed("double", with!(x => move || x.get() * 2));
    double.activate();
    let seen = Log::<i32>::default();
    let effect = vm.effect(with!(double, seen => move || seen.push(double.get())));

    effect.start().unwrap();
    assert_eq!(frame_sources(&effect), ["double"]);
    assert_eq!(frame_versions(&effect), [double.node.version()]);

    x.set(2).unwrap();
    assert_eq!(seen.take(), [2, 4]);
}

#[test]
fn untracked_peek_and_reads_outside_every_frame_record_nothing_and_no_node_depends_on_itself() {
    // R5.5, R16.8
    let _serial = serial();
    let vm = TestVm::new("untracked");
    let a = vm.state("a", 1);
    let b = vm.state("b", 2);
    assert_eq!(a.get(), 1);
    assert_eq!(observers(&a.node), 0);

    let seen = Log::<i32>::default();
    let effect = vm.effect(with!(a, b, seen => move || {
        seen.push(untracked(|| a.get()));
        seen.push(b.peek());
    }));
    effect.start().unwrap();
    assert!(frame_sources(&effect).is_empty());
    assert_eq!(seen.take(), [1, 2]);

    // A memo that reads itself records no edge to itself.
    let slot = Arc::new(OnceLock::<Derived<i32>>::new());
    let own = vm.memo(with!(slot => move |_| slot.get().unwrap().try_get().unwrap_or(0) + 1));
    slot.set(own.clone()).ok().unwrap();
    assert!(matches!(own.try_get(), Err(ReactiveError::Cycle(_))));
    assert_eq!(sources(&own), ["memo:invalidate"]);
}

#[test]
fn a_callback_option_and_a_member_computed_are_transparent() {
    // R5.3, R5.4 (prototype: tracking, at graph level)
    let _serial = serial();
    let hub = MessageHub::new();
    let owner = TestVm::on_hub("owner", &hub);
    let child = TestVm::on_hub("child", &hub);
    let mode = owner.state("mode", "light");
    let page = Source::signal(Some(&owner.owner), "page", "home".to_string());
    let page_option: Arc<dyn Fn() -> String + Send + Sync> =
        with!(page => Arc::new(move || page.get()));
    let label = child.computed(
        "label",
        with!(page_option => move || page_option().to_uppercase()),
    );
    let summary = owner.computed(
        "summary",
        with!(label, mode => move || {
            format!("{}/{}", label.get(), mode.get())
        }),
    );
    child.activate();
    owner.activate();
    let names = Names::of(&hub);

    page.set("settings".to_string()).unwrap();
    assert_eq!(names.take(), ["child.label", "owner.summary"]);
    assert_eq!(summary.peek(), "SETTINGS/light");
    // The owner's computed depends on the member's computed, not on the signal behind it.
    assert_eq!(sources(&summary), ["summary:invalidate", "label", "mode"]);
}

#[test]
fn a_sibling_view_model_state_is_tracked() {
    // R5.3 (prototype: tracking)
    let _serial = serial();
    let hub = MessageHub::new();
    let owner = TestVm::on_hub("owner", &hub);
    let sibling = TestVm::on_hub("sibling", &hub);
    let mode = owner.state("mode", "light");
    sibling.computed("echo", with!(mode => move || mode.get().to_uppercase()));
    sibling.activate();
    let names = Names::of(&hub);

    mode.set("dark").unwrap();
    assert_eq!(names.take(), ["owner.mode", "sibling.echo"]);
}

#[test]
fn computeds_that_read_through_untracked_and_peek_record_nothing() {
    // R5.5 (prototype: tracking)
    let _serial = serial();
    let hub = MessageHub::new();
    let owner = TestVm::on_hub("owner", &hub);
    let child = TestVm::on_hub("child", &hub);
    let mode = owner.state("mode", "light");
    let page = Source::signal(Some(&owner.owner), "page", "home");
    let label = child.computed("label", with!(page => move || page.get().to_uppercase()));
    owner.computed(
        "summary",
        with!(label, mode => move || format!("{}/{}", label.get(), mode.get())),
    );
    let peeked = owner.computed("peeked", with!(page => move || page.peek()));
    let hidden = owner.computed("hidden", with!(mode => move || untracked(|| mode.get())));
    child.activate();
    owner.activate();
    let names = Names::of(&hub);

    mode.set("dark").unwrap();
    page.set("about").unwrap();
    assert_eq!(
        names.take(),
        [
            "owner.mode",
            "owner.summary",
            "child.label",
            "owner.summary"
        ]
    );
    assert_eq!(peeked.peek(), "home");
    assert_eq!(hidden.peek(), "light");
}

/// A store outside the graph, and a view-model whose computed and memo read it.
struct Bookmark {
    vm: TestVm,
    store: Arc<Mutex<BTreeSet<&'static str>>>,
    marked: Derived<bool>,
    upper: Derived<String>,
}

fn bookmark(hub: &MessageHub) -> Bookmark {
    let vm = TestVm::on_hub("bookmark", hub);
    let store = Arc::new(Mutex::new(BTreeSet::new()));
    let marked = vm.computed("marked", with!(store => move || lock(&store).contains("a")));
    let upper = vm.memo(with!(store => move |_| {
        lock(&store).iter().copied().collect::<Vec<_>>().join(",").to_uppercase()
    }));
    vm.computed("memoText", with!(upper => move || upper.get()));
    Bookmark {
        vm,
        store,
        marked,
        upper,
    }
}

#[test]
fn invalidate_re_evaluates_a_computed_over_an_outside_input_and_announces_only_a_change() {
    // R6.1, R3.10 (prototype: tracking)
    let _serial = serial();
    let hub = MessageHub::new();
    let bookmark = bookmark(&hub);
    bookmark.vm.activate();
    let names = Names::of(&hub);

    bookmark.marked.invalidate().unwrap();
    assert!(names.take().is_empty());

    lock(&bookmark.store).insert("a");
    bookmark.marked.invalidate().unwrap();
    assert_eq!(names.take(), ["bookmark.marked"]);
    assert!(bookmark.marked.peek());
}

#[test]
fn memo_invalidate_re_evaluates_the_memo_and_its_dependents() {
    // R6.1, R3.11 (prototype: tracking)
    let _serial = serial();
    let hub = MessageHub::new();
    let bookmark = bookmark(&hub);
    bookmark.vm.activate();
    let names = Names::of(&hub);

    lock(&bookmark.store).insert("b");
    bookmark.upper.invalidate().unwrap();
    assert_eq!(names.take(), ["bookmark.memoText"]);
    assert_eq!(bookmark.upper.peek(), "B");
}

#[test]
fn invalidate_reaches_the_readers_of_a_computed_of_a_view_model_that_is_not_activated() {
    // R6.1, R6.4 (prototype: tracking)
    let _serial = serial();
    let hub = MessageHub::new();
    let bookmark = bookmark(&hub);
    let reader = TestVm::on_hub("reader", &hub);
    let marked = bookmark.marked.clone();
    reader.computed("text", move || if marked.get() { "marked" } else { "free" });
    reader.activate();
    let names = Names::of(&hub);

    lock(&bookmark.store).insert("a");
    bookmark.marked.invalidate().unwrap();
    assert_eq!(names.take(), ["reader.text"]);
}

#[test]
fn reads_after_disposal_return_the_last_value_and_record_no_edge() {
    // R5.6, R6.2, R16.8
    let _serial = serial();
    let vm = TestVm::new("disposed");
    let x = vm.state("x", 1);
    let doubled = vm.computed("doubled", with!(x => move || x.get() * 2));
    let calls = Arc::new(AtomicUsize::new(0));
    let never = vm.memo(with!(x, calls => move |_: Option<&i32>| {
        calls.fetch_add(1, Ordering::SeqCst);
        x.get() + 1
    }));
    let slot = Arc::new(OnceLock::<Derived<i32>>::new());
    let own = vm.memo(with!(slot => move |_| slot.get().unwrap().try_get().unwrap_or(-1) + 1));
    slot.set(own.clone()).ok().unwrap();
    vm.activate();
    assert_eq!(doubled.peek(), 2);

    vm.vm.dispose().unwrap();
    // A write to a disposed owner is ignored without an error (R6.2).
    x.set(5).unwrap();
    assert_eq!(x.peek(), 1);

    let reader = TestVm::new("reader");
    let seen = Log::<(i32, i32, i32)>::default();
    let effect = reader.effect(with!(doubled, x, never, seen => move || {
        seen.push((doubled.get(), x.get(), never.get()));
    }));
    effect.start().unwrap();
    assert_eq!(seen.take(), [(2, 1, 2)]);
    assert!(frame_sources(&effect).is_empty());
    assert_eq!(observers(&doubled.node), 0);

    // A memo that was never evaluated calls its function on each read, without memoizing.
    assert_eq!(never.peek(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // A read of it during that call is a cycle, also when the function catches it.
    assert!(matches!(own.try_get(), Err(ReactiveError::Cycle(_))));
}

#[test]
fn a_direct_call_after_disposal_keeps_the_variant_of_the_error_it_reads() {
    // R5.6, R16.7
    let _serial = serial();
    let live = TestVm::new("live");
    let n = live.state("n", 1);
    let writes = live.computed(
        "writes",
        with!(n => move || {
            let _ignored = n.set(5);
            0
        }),
    );
    let gone = TestVm::new("gone");
    let never = gone.memo(with!(writes => move |_: Option<&i32>| writes.get()));
    gone.vm.dispose().unwrap();

    assert!(matches!(writes.try_get(), Err(ReactiveError::Write(_))));
    assert!(matches!(never.try_get(), Err(ReactiveError::Write(_))));
}

#[test]
fn a_thread_spawned_inside_a_frame_records_nothing_into_it() {
    // R18.7
    let _serial = serial();
    let vm = TestVm::new("threads");
    let x = vm.state("x", 1);
    let y = vm.state("y", 2);
    let sum = vm.computed(
        "sum",
        with!(x, y => move || {
            let from_thread = std::thread::scope(|scope| scope.spawn(|| x.get()).join().unwrap());
            from_thread + y.get()
        }),
    );
    vm.activate();

    assert_eq!(sum.peek(), 3);
    assert_eq!(sources(&sum), ["sum:invalidate", "y"]);
    assert_eq!(observers(&x.node), 0);
}
