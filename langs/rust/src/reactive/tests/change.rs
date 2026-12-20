//! Change scopes (R7): the prototype's `settle` cases of change scopes and
//! hub transactions, and the TypeScript change cases.

use super::support::{panic_of, serial, Log, TestVm};
use crate::reactive::{change, set_development_diagnostics, Derived, ReactiveError, Source};

struct Diamond {
    vm: TestVm,
    a: Source<i32>,
    d: Derived<String>,
}

fn diamond(name: &str) -> Diamond {
    let vm = TestVm::new(name);
    let a = vm.state("a", 1);
    let b = vm.computed("b", with!(a => move || a.get() + 1));
    let c = vm.computed("c", with!(a => move || a.get() * 10));
    let d = vm.computed(
        "d",
        with!(b, c => move || format!("{}:{}", b.get(), c.get())),
    );
    vm.activate();
    Diamond { vm, a, d }
}

const ALL: [&str; 4] = ["diamond.a", "diamond.b", "diamond.c", "diamond.d"];

#[test]
fn writes_inside_a_scope_settle_once_at_the_outermost_exit_and_reads_inside_it_are_fresh() {
    // R7.1, R7.2 (prototype: settle)
    let _serial = serial();
    let Diamond { vm, a, d } = diamond("diamond");
    let names = vm.names();
    let inside = Log::new();

    change(|| {
        a.set(2).unwrap();
        inside.push(d.get());
        a.set(3).unwrap();
        change(|| a.set(4).unwrap()).unwrap();
        // The writes commit without settling: nothing is announced yet.
        assert!(names.take().is_empty());
    })
    .unwrap();
    assert_eq!(inside.take(), ["3:20"]);
    assert_eq!(names.take(), ALL);
    assert_eq!(d.peek(), "5:40");

    // A value that changed and changed back is not announced.
    change(|| {
        a.set(9).unwrap();
        a.set(4).unwrap();
    })
    .unwrap();
    assert!(names.take().is_empty());
    assert_eq!(d.peek(), "5:40");
}

#[test]
fn a_panicking_body_keeps_its_writes_settles_drains_and_resumes_its_panic() {
    // R7.1, R7.3 (prototype: settle)
    let _serial = serial();
    let Diamond { vm, a, d } = diamond("diamond");
    let names = vm.names();

    let text = panic_of(|| {
        let _ = change(|| {
            a.set(7).unwrap();
            panic!("body failed");
        });
    });
    assert_eq!(text, "body failed");
    assert_eq!(a.peek(), 7);
    assert_eq!(d.peek(), "8:70");
    assert_eq!(names.take(), ALL);
}

#[test]
fn a_drain_error_does_not_replace_the_panic_of_the_body() {
    // R7.3, R9.6
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = TestVm::new("runaway");
    let go = vm.state("go", false);
    let count = vm.state("count", 0_u64);
    let effect = vm.effect(with!(go, count => move || {
        if go.get() {
            let _ = count.set(count.get() + 1);
        }
    }));
    effect.start().unwrap();

    let text = panic_of(|| {
        let _ = change(|| {
            go.set(true).unwrap();
            panic!("body failed");
        });
    });
    assert_eq!(text, "body failed");
    // The drain ran into the bound, and its error was dropped for the panic.
    assert_eq!(count.peek(), 10_000);
}

#[test]
fn change_inside_an_evaluation_frame_returns_the_write_error() {
    // R7.4, R16.7
    let _serial = serial();
    let vm = TestVm::new("frame");
    let refused = Log::<ReactiveError>::default();
    let bad = vm.computed(
        "bad",
        with!(refused => move || {
            if let Err(error) = change(|| 1) {
                refused.push(error);
            }
            0
        }),
    );
    vm.activate();

    assert!(matches!(bad.try_get(), Err(ReactiveError::Write(_))));
    assert!(matches!(
        refused.take().first(),
        Some(ReactiveError::Write(_))
    ));
}

#[test]
fn a_change_scope_opens_no_hub_batch() {
    // R7.5 (prototype: settle)
    let _serial = serial();
    let Diamond { vm, a, .. } = diamond("diamond");
    let names = vm.names();

    change(|| {
        a.set(2).unwrap();
        // A direct send inside the scope is delivered at once.
        vm.vm.notify_property_changed("manual");
        assert_eq!(names.take(), ["diamond.manual"]);
    })
    .unwrap();
    assert_eq!(names.take(), ALL);
}

#[test]
fn inside_hub_batch_the_local_names_go_at_once_and_the_hub_messages_wait() {
    // R7.5, R8.3, R9.7 (prototype: settle)
    let _serial = serial();
    let Diamond { vm, a, .. } = diamond("diamond");
    let deliveries = vm.deliveries();
    let log = deliveries.log.clone();

    vm.vm.hub().batch(|| {
        a.set(2).unwrap();
        assert_eq!(
            log.take(),
            [
                "local:diamond.a",
                "local:diamond.b",
                "local:diamond.c",
                "local:diamond.d"
            ]
        );
    });
    assert_eq!(
        deliveries.log.take(),
        [
            "hub:diamond.a",
            "hub:diamond.b",
            "hub:diamond.c",
            "hub:diamond.d"
        ]
    );
}

#[test]
fn hub_batch_opens_no_change_scope_so_two_writes_are_two_settles() {
    // R7.5, R6.9 (prototype: settle)
    let _serial = serial();
    let Diamond { vm, a, .. } = diamond("diamond");
    let names = vm.names();

    vm.vm.hub().batch(|| {
        a.set(2).unwrap();
        a.set(3).unwrap();
    });
    let announced = names.take();
    assert_eq!(
        announced.iter().filter(|name| *name == "diamond.d").count(),
        2
    );
}
