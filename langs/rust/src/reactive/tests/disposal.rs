//! The dispose sequence with reactions and the graph release (R13.3, R17):
//! ports the prototype's `dispose`, `attack-r1-dispose` and
//! `attack-r2-dispose` files, with a `Weak` from `vm.core.downgrade()` for
//! each `WeakRef` probe (§4.7), and checks that each dispose entry point
//! tears the reactions down first.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::reactions::{cleanup, host, reaction_count};
use super::support::{frame_sources, observers, serial, Log};
use crate::reactive::native::read;
use crate::reactive::reactions::{Cleanup, ReactionOptions};
use crate::reactive::{activate, take_reports, untracked, Frame, State};
use crate::{
    lock, AggregateVm1, AsyncResourceRetention, AsyncResourceStatus, AsyncResourceVm, ComponentVm,
    CompositeVm, ConstructionStatus, GroupVm, Message, MessageHub, NullDispatcher, RelayCommand,
    VmNode,
};

/// A view-model on `hub`.
fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// Logs the property names that `hub` delivers for the sender `sender`.
fn names_of(hub: &MessageHub, sender: &'static str, log: &Log) -> crate::Subscription {
    hub.subscribe(with!(log => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == sender {
                log.push(change.property_name.to_string());
            }
        }
    }))
}

/// The reactions of the view-model whose core is `vm`'s, in index order.
fn reactions_of(vm: &ComponentVm) -> Vec<Arc<crate::reactive::reactions::Reaction>> {
    let state = vm.core.with_reactive(|reactive| reactive.state.clone());
    state.map_or_else(Vec::new, |state| lock(&state.reactions.list).clone())
}

// ── The dispose order (R13.3) ────────────────────────────────────────────────

#[test]
fn the_teardowns_come_first_then_the_members_disposed_the_hook_the_resources_and_the_commands() {
    // R10.9, R13.3 (prototype: dispose dispose order and retention case 1):
    // teardowns last in first out, the member, Disposed and the dispose hook,
    // the own() resources last in first out with the helper command, the
    // streams, then the built-in commands
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let owner = on_hub("owner", &hub);
    let member = on_hub("member", &hub);
    member.on_dispose(with!(log => move || {
        log.push("member:dispose");
        Ok(())
    }));
    owner.reactive().member(&member).unwrap();
    let command = owner.reactive().relay_command(RelayCommand::builder());
    for label in ["a", "b"] {
        owner
            .reactive()
            .while_constructed(with!(log => move || cleanup(&log, format!("teardown:{label}"))))
            .detach();
    }
    owner.own(with!(log => move || log.push("own:first")));
    owner.own(with!(log => move || log.push("own:last")));
    owner.on_dispose(with!(log => move || {
        log.push("onDispose");
        Ok(())
    }));
    let _command = command
        .can_execute_changed()
        .subscribe_with_completion(|_| {}, with!(log => move || log.push("command:disposed")));
    let _streams = owner
        .property_changed()
        .subscribe_with_completion(|_| {}, with!(log => move || log.push("streams")));
    let _builtin = owner
        .reconstruct_command()
        .can_execute_changed()
        .subscribe_with_completion(|_| {}, with!(log => move || log.push("builtin:disposed")));
    let _disposed = hub.subscribe(with!(log => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.status == ConstructionStatus::Disposed {
                log.push(format!("Disposed:{}", change.sender_name));
            }
        }
    }));
    owner.construct().unwrap();
    owner.dispose().unwrap();
    assert_eq!(
        log.take(),
        [
            "teardown:b",
            "teardown:a",
            "Disposed:member",
            "member:dispose",
            "Disposed:owner",
            "onDispose",
            "own:last",
            "own:first",
            "command:disposed",
            "streams",
            "builtin:disposed"
        ]
    );
}

#[test]
fn a_dispose_from_constructed_runs_every_cleanup_and_no_destruct_hook() {
    // R13.3 step 2 (prototype: attack-r1 lifecycle L6, attack-r2 lifecycle
    // LC3): an owner effect's cleanup runs before its member is disposed
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    let part = ComponentVm::new("member");
    part.on_destruct(with!(log => move || {
        log.push("destruct:member");
        Ok(())
    }));
    part.on_dispose(with!(log => move || {
        log.push("member:dispose");
        Ok(())
    }));
    owner.on_destruct(with!(log => move || {
        log.push("destruct:owner");
        Ok(())
    }));
    owner.reactive().member(&part).unwrap();
    owner
        .reactive()
        .effect(with!(part, log => move || {
            let (part, log) = (part.clone(), log.clone());
            Some(Box::new(move || {
                log.push(format!("effect:cleanup(member={:?})", untracked(|| part.status())));
            }) as Cleanup)
        }))
        .detach();
    owner
        .reactive()
        .while_constructed(with!(log => move || cleanup(&log, "teardown")))
        .detach();
    owner.construct().unwrap();
    owner.dispose().unwrap();
    assert_eq!(
        log.take(),
        [
            "teardown",
            "effect:cleanup(member=Constructed)",
            "member:dispose"
        ]
    );
}

#[test]
fn an_alive_reaction_is_torn_down_at_the_disposal_start() {
    // R12.5, R13.3 step 2: in every status, until the disposal starts; a
    // member's dispose hook writes before the owner publishes Disposed
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let member = ComponentVm::new("member");
    member.on_dispose(with!(n => move || {
        n.set(9).unwrap();
        Ok(())
    }));
    vm.reactive().member(&member).unwrap();
    activate(&vm);
    vm.reactive()
        .reaction(
            with!(n => move || n.get()),
            with!(log => move |value: &i32, _: &i32| log.push(format!("alive:{value}"))),
            ReactionOptions {
                alive: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    let reactions = reactions_of(&vm);
    n.set(1).unwrap();
    vm.dispose().unwrap();
    assert_eq!(n.peek(), 9, "the write was accepted");
    assert_eq!(log.take(), ["alive:1"]);
    assert!(!reactions[0].is_started());
    assert!(frame_sources(reactions[0].frame()).is_empty());
}

// ── Each dispose entry point tears the reactions down first (R13.3) ──────────

/// A setup on `reactive` whose teardown logs what `probe` reads.
fn probing<D: crate::Dispatcher>(
    reactive: &crate::reactive::Reactive<D>,
    log: &Log,
    probe: impl Fn() -> String + Send + Sync + 'static,
) {
    let probe = Arc::new(probe);
    reactive
        .while_constructed(with!(log, probe => move || {
            let (log, probe) = (log.clone(), probe.clone());
            Some(Box::new(move || log.push(format!("teardown:{}", probe()))) as Cleanup)
        }))
        .detach();
}

#[test]
fn a_component_tears_its_reactions_down_before_its_members() {
    // R13.3 step 2: `ComponentVm::dispose`
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let member = ComponentVm::new("member");
    vm.reactive().member(&member).unwrap();
    probing(
        &vm.reactive(),
        &log,
        with!(vm, member => move || {
            format!("{:?}/{:?}", untracked(|| vm.status()), member.status())
        }),
    );
    vm.construct().unwrap();
    vm.dispose().unwrap();
    assert_eq!(log.take(), ["teardown:Constructed/Constructed"]);
}

#[test]
fn a_composite_and_a_group_tear_their_reactions_down_before_their_children() {
    // R13.3 step 2: `CompositeVm::dispose`, `GroupVm::dispose`
    let _serial = serial();
    let log = Log::new();
    let composite = CompositeVm::<ComponentVm>::new("composite");
    let child = ComponentVm::new("child");
    composite.add(child.clone()).unwrap();
    probing(
        &composite.reactive(),
        &log,
        with!(composite, child => move || {
            format!("composite {:?}/{:?}", untracked(|| composite.status()), child.status())
        }),
    );
    let group = GroupVm::<ComponentVm>::new("group");
    let item = ComponentVm::new("item");
    group.add(item.clone()).unwrap();
    probing(
        &group.reactive(),
        &log,
        with!(group, item => move || {
            format!("group {:?}/{:?}", untracked(|| group.status()), item.status())
        }),
    );
    composite.construct().unwrap();
    group.construct().unwrap();
    composite.dispose().unwrap();
    group.dispose().unwrap();
    assert_eq!(
        log.take(),
        [
            "teardown:composite Constructed/Constructed",
            "teardown:group Constructed/Constructed"
        ]
    );
    assert_eq!(child.status(), ConstructionStatus::Disposed);
    assert_eq!(item.status(), ConstructionStatus::Disposed);
}

#[test]
fn an_aggregate_tears_its_reactions_down_before_its_slots() {
    // R13.3 step 2: the aggregate `dispose`, before `begin_dispose`
    let _serial = serial();
    let log = Log::new();
    let slot = ComponentVm::new("slot");
    let aggregate = AggregateVm1::new("aggregate", slot.clone());
    probing(
        &aggregate.reactive(),
        &log,
        with!(slot => move || {
            format!("{:?}", slot.status())
        }),
    );
    aggregate.construct().unwrap();
    aggregate.dispose().unwrap();
    assert_eq!(log.take(), ["teardown:Constructed"]);
    assert_eq!(slot.status(), ConstructionStatus::Disposed);
}

#[test]
fn a_resource_tears_its_reactions_down_before_its_machine() {
    // R13.3 step 2: `AsyncResourceVm::dispose`, before the machine teardown:
    // the teardown can still reset the resource, which releases its value
    let _serial = serial();
    let log = Log::new();
    let resource = AsyncResourceVm::with_initial_value(
        "resource",
        "",
        MessageHub::new(),
        NullDispatcher::new(),
        |_| Ok(1),
        1,
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(
            with!(log => move |value: i32| log.push(format!("released:{value}"))),
        )),
    );
    probing(
        &resource.reactive(),
        &log,
        with!(resource => move || {
            resource.reset();
            format!("{:?}", resource.resource_status())
        }),
    );
    resource.construct().unwrap();
    resource.dispose().unwrap();
    assert_eq!(log.take(), ["released:1", "teardown:Idle"]);
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
}

#[test]
fn a_deferred_container_disposal_tears_its_reactions_down_at_the_call() {
    // R13.3 steps 1 and 2: a dispose that the container's own publication
    // defers starts at the call; the rest runs when the publication ends
    let _serial = serial();
    let log = Log::new();
    let list = CompositeVm::<ComponentVm>::new("list");
    list.reactive()
        .while_constructed(with!(log => move || cleanup(&log, "teardown")))
        .detach();
    list.construct().unwrap();
    let _dispose = list
        .collection_changed()
        .subscribe(with!(list, log => move |_| {
            list.dispose().unwrap();
            log.push(format!("deferred@{:?}", untracked(|| list.status())));
        }));
    list.add(ComponentVm::new("child")).unwrap();
    assert_eq!(log.take(), ["teardown", "deferred@Constructed"]);
    assert_eq!(list.status(), ConstructionStatus::Disposed);
    assert_eq!(
        reaction_count(&list.reactive()),
        0,
        "released at the deferred run"
    );
}

#[test]
fn a_deferred_group_disposal_tears_its_reactions_down_at_the_call() {
    // R13.3 steps 1 and 2, the group case of the composite test above: a dispose
    // that the group's own publication defers starts at the call, and the
    // teardown comes before the deferred run
    let _serial = serial();
    let log = Log::new();
    let group = GroupVm::<ComponentVm>::new("group");
    group
        .reactive()
        .while_constructed(with!(log => move || cleanup(&log, "teardown")))
        .detach();
    group.construct().unwrap();
    let _dispose = group
        .collection_changed()
        .subscribe(with!(group, log => move |_| {
            group.dispose().unwrap();
            log.push(format!("deferred@{:?}", untracked(|| group.status())));
        }));
    group.add(ComponentVm::new("child")).unwrap();
    assert_eq!(log.take(), ["teardown", "deferred@Constructed"]);
    assert_eq!(group.status(), ConstructionStatus::Disposed);
    assert_eq!(
        reaction_count(&group.reactive()),
        0,
        "released at the deferred run"
    );
}

// ── Disposal during propagation (attack-r1-dispose, attack-r2-dispose) ───────

#[test]
fn a_disposal_publishes_nothing_and_the_nodes_keep_their_last_values_with_no_edges() {
    // R5.6, R17.1 (prototype: dispose dispose order and retention case 2)
    let _serial = serial();
    let hub = MessageHub::new();
    let log = Log::new();
    let settings = on_hub("settings", &hub);
    let theme = settings
        .reactive()
        .observable("theme", "light".to_string())
        .unwrap();
    let item = on_hub("item", &hub);
    let label = item
        .reactive()
        .computed("label", with!(theme => move || theme.get().to_uppercase()))
        .unwrap();
    item.on_dispose(with!(theme => move || {
        theme.set("from-dispose".to_string()).unwrap();
        Ok(())
    }));
    activate(&item);
    let reader = on_hub("reader", &hub);
    let echo = reader
        .reactive()
        .computed("echo", with!(label => move || label.get()))
        .unwrap();
    activate(&reader);
    let _names = names_of(&hub, "item", &log);
    item.dispose().unwrap();
    assert!(
        log.take().is_empty(),
        "the write in the hook evaluated nothing of the item"
    );
    assert_eq!(label.get(), "LIGHT", "the last value");
    theme.set("dark".to_string()).unwrap();
    assert!(log.take().is_empty());
    assert_eq!(label.get(), "LIGHT");
    assert_eq!(echo.get(), "LIGHT");
    assert_eq!(observers(&label.0.node), 0, "the reader lost the edge");
    assert_eq!(observers(&theme.0.node), 0, "the label lost its source");
    // R5.6: a read after the disposal records nothing.
    reader
        .reactive()
        .effect(with!(label => move || {
            label.get();
            None
        }))
        .detach();
    reader.construct().unwrap();
    assert_eq!(observers(&label.0.node), 0);
}

#[test]
fn an_effect_that_disposes_its_own_view_model_keeps_no_edge_to_what_it_read() {
    // R12.4, R17.1 (prototype: dispose dispose order and retention case 3): a reaction
    // stopped during its own run keeps none of that run's reads
    let _serial = serial();
    let settings = ComponentVm::new("settings");
    let theme = settings.reactive().observable("theme", "light").unwrap();
    let unit = settings.reactive().observable("unit", "s").unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::new("self");
    vm.reactive()
        .effect(with!(vm, theme, unit, runs => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            if theme.get() != "stop" {
                return None;
            }
            // A dependency that is new in this run, read before the disposal.
            unit.get();
            vm.dispose().unwrap();
            None
        }))
        .detach();
    vm.construct().unwrap();
    let core = vm.core.downgrade();
    theme.set("stop").unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    theme.set("again").unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(observers(&theme.0.node), 0);
    assert_eq!(observers(&unit.0.node), 0);
    // R17.1: the effect function that captured the view-model was dropped,
    // although it was running when the release came.
    drop(vm);
    assert!(core.upgrade().is_none());
}

#[test]
fn a_write_to_the_owner_while_its_members_are_disposed_is_accepted() {
    // R13.3 step 3 (prototype: attack-r1 dispose D2): the owner is still
    // Constructed and still announces
    let _serial = serial();
    let hub = MessageHub::new();
    let log = Log::new();
    let owner = on_hub("owner", &hub);
    let count = owner.reactive().observable("count", 0).unwrap();
    let member = on_hub("member", &hub);
    member.on_dispose(with!(owner, count, log => move || {
        log.push(format!("{:?}", untracked(|| owner.status())));
        count.set(5).unwrap();
        log.push(count.peek().to_string());
        Ok(())
    }));
    owner.reactive().member(&member).unwrap();
    owner.construct().unwrap();
    let _names = names_of(&hub, "owner", &log);
    owner.dispose().unwrap();
    assert_eq!(log.take(), ["Constructed", "count", "5"]);
}

#[test]
fn a_dispose_inside_a_change_scope_announces_nothing_and_later_writes_are_ignored() {
    // R17.4 (prototype: attack-r1 dispose D3)
    let _serial = serial();
    let hub = MessageHub::new();
    let log = Log::new();
    let vm = on_hub("pair", &hub);
    let a = vm.reactive().observable("a", 0).unwrap();
    let b = vm.reactive().observable("b", 0).unwrap();
    let sum = vm
        .reactive()
        .computed("sum", with!(a, b => move || a.get() + b.get()))
        .unwrap();
    activate(&vm);
    let _names = names_of(&hub, "pair", &log);
    vm.reactive()
        .change(|| {
            a.set(1).unwrap();
            vm.dispose().unwrap();
            b.set(2).unwrap();
        })
        .unwrap();
    assert!(log.take().is_empty());
    assert_eq!(a.peek(), 1);
    assert_eq!(b.peek(), 0);
    assert_eq!(sum.get(), 0);
}

#[test]
fn a_computed_that_reads_a_disposed_member_sees_its_last_values() {
    // R5.6, R17.1 (prototype: attack-r1 dispose D4)
    let _serial = serial();
    let hub = MessageHub::new();
    let child = on_hub("text", &hub);
    let text = child
        .reactive()
        .observable("text", "a".to_string())
        .unwrap();
    let upper = child
        .reactive()
        .computed("upper", with!(text => move || text.get().to_uppercase()))
        .unwrap();
    let owner = on_hub("owner", &hub);
    let suffix = owner
        .reactive()
        .observable("suffix", String::new())
        .unwrap();
    owner.reactive().member(&child).unwrap();
    let label = owner
        .reactive()
        .computed(
            "label",
            with!(child, upper, suffix => move || {
                let gone = if child.is_constructed() { "" } else { "gone:" };
                format!("{gone}{}{}", upper.get(), suffix.get())
            }),
        )
        .unwrap();
    owner.construct().unwrap();
    let labels = Log::new();
    let _labels = hub.subscribe(with!(label, labels => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "owner" && change.property_name == "label" {
                labels.push(label.get());
            }
        }
    }));
    text.set("b".to_string()).unwrap();
    child.dispose().unwrap();
    text.set("c".to_string()).unwrap();
    suffix.set("!".to_string()).unwrap();
    assert_eq!(labels.take(), ["B", "gone:B", "gone:B!"]);
    assert_eq!(label.get(), "gone:B!");
}

#[test]
fn a_source_disposed_by_an_observer_during_a_drain_leaves_its_dependents_consistent() {
    // R17.1 (prototype: attack-r1 dispose D5)
    let _serial = serial();
    let hub = MessageHub::new();
    let settings = on_hub("settings", &hub);
    let theme = settings
        .reactive()
        .observable("theme", "light".to_string())
        .unwrap();
    let items: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|name| {
            let item = on_hub(name, &hub);
            let label = item
                .reactive()
                .computed("label", with!(theme => move || theme.get().to_uppercase()))
                .unwrap();
            activate(&item);
            (item, label)
        })
        .collect();
    let (a, b) = (items[0].1.clone(), items[1].1.clone());
    let seen = Log::new();
    let _seen = hub.subscribe(with!(settings, a, b, seen => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "a" {
                settings.dispose().unwrap();
            }
            if ["a", "b"].contains(&&*change.sender_name) {
                seen.push(format!("{}={}/{}", change.sender_name, a.get(), b.get()));
            }
        }
    }));
    theme.set("dark".to_string()).unwrap();
    theme.set("ignored".to_string()).unwrap();
    assert_eq!(seen.take(), ["a=DARK/DARK", "b=DARK/DARK"]);
    drop(items);
}

#[test]
fn an_owner_disposed_by_its_members_construct_hook_during_the_walk_ends_disposed() {
    // R13.3 (prototype: attack-r1 dispose D6): no reaction of the owner ever
    // starts
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    let member = |name: &'static str| {
        let vm = ComponentVm::new(name);
        vm.on_dispose(with!(log => move || {
            log.push(format!("{name}:dispose"));
            Ok(())
        }));
        vm
    };
    let first = member("first");
    let second = member("second");
    first.on_construct(with!(owner => move || {
        owner.dispose().unwrap();
        Ok(())
    }));
    owner.reactive().member(&first).unwrap();
    owner.reactive().member(&second).unwrap();
    owner
        .reactive()
        .effect(with!(log => move || {
            log.push("effect:run");
            cleanup(&log, "effect:cleanup")
        }))
        .detach();
    owner.on_dispose(with!(log => move || {
        log.push("owner:dispose");
        Ok(())
    }));
    let _ = owner.construct();
    assert_eq!(owner.status(), ConstructionStatus::Disposed);
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.status(), ConstructionStatus::Disposed);
    let logged = log.take();
    assert!(
        !logged.iter().any(|entry| entry.starts_with("effect")),
        "{logged:?}"
    );
    assert_eq!(logged.last().map(String::as_str), Some("owner:dispose"));
    assert_eq!(logged.len(), 3, "{logged:?}");
}

#[test]
fn a_memo_or_a_computed_that_was_never_read_before_the_disposal_calls_its_function() {
    // R5.6, R17.1 (prototype: attack-r2 dispose DD3, DD4): the graph release
    // keeps the function of a node with no outcome
    let _serial = serial();
    let vm = ComponentVm::new("box");
    let memo = vm.reactive().memo(|_: Option<&i32>| 21 * 2);
    let doubled = vm.reactive().computed("doubled", || 21 * 2).unwrap();
    activate(&vm);
    let evaluated = vm.reactive().memo(|_: Option<&i32>| 1);
    assert_eq!(evaluated.get(), 1);
    vm.dispose().unwrap();
    assert_eq!(memo.get(), 42);
    assert_eq!(doubled.get(), 42);
    assert_eq!(evaluated.get(), 1);
}

#[test]
fn a_view_model_disposed_by_an_observer_during_a_producer_flush_announces_its_accepted_writes() {
    // R9.5, R9.8 (prototype: attack-r2 dispose DD5): the later direct send
    // is dropped
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = on_hub("mixed", &hub);
    let source = vm.reactive().observable("source", 0).unwrap();
    let a = vm.reactive().observable("a", 0).unwrap();
    let b = vm.reactive().observable("b", 0).unwrap();
    vm.reactive()
        .effect(with!(vm, source, a, b => move || {
            let value = source.get();
            if value != 0 {
                a.set(value).unwrap();
                b.set(value).unwrap();
                vm.notify_property_changed("legacy");
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    let _dispose = hub.subscribe(with!(vm => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "mixed" && change.property_name == "a" {
                vm.dispose().unwrap();
            }
        }
    }));
    let log = Log::new();
    let _names = names_of(&hub, "mixed", &log);
    source.set(1).unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(log.take(), ["source", "a", "b"]);
    assert!(take_reports().is_empty());
}

#[test]
fn a_write_accepted_before_the_disposal_during_a_drain_is_still_announced() {
    // R9.5 (prototype: attack-r2 dispose DD7)
    let _serial = serial();
    let hub = MessageHub::new();
    let dialog = on_hub("dialog", &hub);
    let result = dialog
        .reactive()
        .observable("result", String::new())
        .unwrap();
    let hand = on_hub("hand", &hub);
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", 0).unwrap();
    let _close = hub.subscribe(with!(dialog, result, hand => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "trigger" {
                result.set("ok".to_string()).unwrap();
                dialog.dispose().unwrap();
                hand.notify_property_changed("result");
                hand.dispose().unwrap();
            }
        }
    }));
    let results = Log::new();
    let _results = hub.subscribe(with!(results => move |message| {
        if let Message::PropertyChanged(change) = message {
            if change.property_name == "result" {
                results.push(change.sender_name.to_string());
            }
        }
    }));
    go.set(1).unwrap();
    assert_eq!(result.peek(), "ok");
    let mut senders = results.take();
    senders.sort();
    assert_eq!(senders, ["dialog", "hand"]);
}

#[test]
fn an_effect_cleanup_that_disposes_its_view_model_during_a_destruct_ends_disposed() {
    // R13.2 step 3 (prototype: attack-r2 dispose DD6): the destruct then runs
    // neither its members nor its hook
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.reactive()
        .effect(with!(vm, n, log => move || {
            log.push(format!("run:{}", n.get()));
            let (vm, log) = (vm.clone(), log.clone());
            Some(Box::new(move || {
                log.push("cleanup");
                vm.dispose().unwrap();
            }) as Cleanup)
        }))
        .detach();
    vm.reactive()
        .while_constructed(with!(log => move || cleanup(&log, "teardown")))
        .detach();
    vm.on_destruct(with!(log => move || {
        log.push("destruct");
        Ok(())
    }));
    vm.on_dispose(with!(log => move || {
        log.push("dispose");
        Ok(())
    }));
    vm.construct().unwrap();
    vm.destruct().unwrap();
    n.set(1).unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(log.take(), ["run:0", "teardown", "cleanup", "dispose"]);
    assert!(take_reports().is_empty());
}

// ── The graph release and retention (R17) ────────────────────────────────────

/// Writes `source` a few times, as a long-lived source that keeps changing.
fn churn(source: &State<String>) {
    for round in 0..5 {
        source.set(format!("theme-{round}")).unwrap();
    }
}

#[test]
fn the_graph_release_drops_the_closures_that_capture_the_view_model_strongly() {
    // R10.9, R17.1, R17.2 (prototype: dispose dispose order and retention
    // case 4): every closure below captures the view-model, so only the
    // release breaks the cycles
    let _serial = serial();
    let settings = ComponentVm::new("settings");
    let theme = settings
        .reactive()
        .observable("theme", "light".to_string())
        .unwrap();
    let make = || {
        let item = ComponentVm::new("item");
        let shade = item
            .reactive()
            .memo(with!(theme => move |_: Option<&String>| {
                format!("{}!", theme.get())
            }));
        item.reactive()
            .computed(
                "label",
                with!(item, shade, theme => move || {
                    format!("{}{}{:?}", shade.get(), theme.get(), untracked(|| item.status()))
                }),
            )
            .unwrap();
        item.reactive()
            .effect(with!(item, theme => move || {
                theme.get();
                untracked(|| item.status());
                None
            }))
            .detach();
        item.reactive()
            .reaction(
                with!(item, theme => move || {
                    untracked(|| item.status());
                    theme.get()
                }),
                with!(item => move |_: &String, _: &String| {
                    untracked(|| item.status());
                }),
                ReactionOptions {
                    alive: true,
                    ..ReactionOptions::default()
                },
            )
            .detach();
        item.reactive()
            .while_constructed(with!(item => move || {
                let item = item.clone();
                Some(Box::new(move || drop(item)) as Cleanup)
            }))
            .detach();
        let command = item
            .reactive()
            .relay_command(
                RelayCommand::builder().can_execute(with!(item, theme => move || {
                    untracked(|| item.status());
                    theme.get() != "x"
                })),
            );
        item.construct().unwrap();
        assert!(command.can_execute());
        theme.set("dark".to_string()).unwrap();
        assert!(command.can_execute());
        let core = item.core.downgrade();
        item.dispose().unwrap();
        core
    };
    let core = make();
    churn(&theme);
    assert!(
        core.upgrade().is_none(),
        "the disposed view-model is released"
    );
    assert_eq!(observers(&theme.0.node), 0);
}

#[test]
fn an_effect_that_disposes_a_view_model_it_read_in_the_same_run_keeps_no_reference_to_it() {
    // R17.2 (prototype: attack-r1 dispose D1, D1c): a node released while
    // the frame runs is not kept by the frame
    let _serial = serial();
    let owner = ComponentVm::new("long_lived");
    owner.construct().unwrap();
    type Holder = Arc<Mutex<Option<(ComponentVm, State<bool>)>>>;
    let holder: Holder = Arc::default();
    let child = ComponentVm::new("child");
    let done = child.reactive().observable("done", false).unwrap();
    let core = child.core.downgrade();
    *lock(&holder) = Some((child, done.clone()));
    owner
        .reactive()
        .effect(with!(holder => move || {
            let (child, done) = lock(&holder).clone()?;
            if done.get() {
                untracked(|| child.dispose()).unwrap();
                *lock(&holder) = None;
            }
            None
        }))
        .detach();
    done.set(true).unwrap();
    let effect = &reactions_of(&owner)[0];
    assert!(
        frame_sources(effect.frame()).is_empty(),
        "the released node is not kept"
    );
    assert_eq!(observers(&done.0.node), 0);
    drop(done);
    assert!(core.upgrade().is_none());
}

#[test]
fn a_member_disposed_early_is_not_kept_by_its_long_lived_owner() {
    // R11.5, R17.5 (prototype: attack-r2 dispose DD1, DD1c)
    let _serial = serial();
    let shell = ComponentVm::new("shell");
    let page = shell.reactive().observable("page", 0).unwrap();
    shell.construct().unwrap();
    let open = || {
        let member = ComponentVm::new("page");
        shell.reactive().member(&member).unwrap();
        member.dispose().unwrap();
        page.set(page.peek() + 1).unwrap();
        member.core.downgrade()
    };
    let core = open();
    assert!(core.upgrade().is_none());
    let never = ComponentVm::new("never");
    let weak = never.core.downgrade();
    never.dispose().unwrap();
    drop(never);
    assert!(weak.upgrade().is_none());
}

#[test]
fn a_disposed_view_model_that_read_long_lived_objects_is_released() {
    // R10.7, R17.2 (prototype: attack-r2 dispose DD2): through native
    // nodes, read() and a helper command's `can_execute()`, while those
    // objects keep changing
    let _serial = serial();
    let common = ComponentVm::new("common");
    let other = ComponentVm::new("other");
    let settings = ComponentVm::new("settings");
    let online = settings.reactive().observable("online", true).unwrap();
    let save = settings
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(online => move || online.get())));
    let make = || {
        let item = ComponentVm::new("item");
        let summary = item
            .reactive()
            .computed(
                "summary",
                with!(item, common, other, online, save => move || {
                    let read_other =
                        read(&other, "is_expanded", || other.is_expanded()).unwrap_or_default();
                    format!(
                        "{}/{}/{}/{}/{:?}",
                        common.is_expanded(),
                        read_other,
                        online.get(),
                        save.can_execute(),
                        untracked(|| item.status())
                    )
                }),
            )
            .unwrap();
        item.reactive()
            .effect(with!(summary => move || {
                summary.get();
                None
            }))
            .detach();
        item.construct().unwrap();
        summary.get();
        let core = item.core.downgrade();
        item.dispose().unwrap();
        core
    };
    let core = make();
    for _ in 0..3 {
        common.toggle_expansion();
        other.toggle_expansion();
        online.set(!online.peek()).unwrap();
        save.can_execute();
    }
    assert!(core.upgrade().is_none());
}

#[test]
fn the_graph_release_forgets_the_command_frames() {
    // R17.1: the list that the helper commands fill; a command frame that
    // read a long-lived node loses that edge
    let _serial = serial();
    let settings = ComponentVm::new("settings");
    let online = settings.reactive().observable("online", true).unwrap();
    let vm = ComponentVm::new("item");
    vm.reactive().observable("anything", 0).unwrap();
    let state = vm
        .core
        .with_reactive(|reactive| reactive.state.clone())
        .unwrap();
    let frame = Frame::command(&state.owner, || {});
    frame
        .evaluate(with!(online => move || online.get()))
        .unwrap();
    lock(&state.registry)
        .command_frames
        .push(Arc::downgrade(&frame));
    assert_eq!(observers(&online.0.node), 1);
    vm.dispose().unwrap();
    assert_eq!(observers(&online.0.node), 0);
    assert!(frame_sources(&frame).is_empty());
}

#[test]
fn a_reaction_torn_down_at_disposal_never_runs_again_and_leaks_nothing() {
    // R13.3 steps 1 and 2, R17.1: a queued run is dropped, and the reaction
    // and its body are released
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let alive = Arc::new(AtomicBool::new(true));
    let (vm, n) = host("host", 0);
    struct Probe(Arc<AtomicBool>);
    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let probe = Probe(Arc::clone(&alive));
    vm.reactive()
        .effect(with!(n, runs => move || {
            let _probe = &probe;
            runs.fetch_add(1, Ordering::SeqCst);
            n.get();
            None
        }))
        .detach();
    vm.construct().unwrap();
    let reaction = Arc::downgrade(&reactions_of(&vm)[0]);
    let hub_writer = hub_dispose_writer(&vm);
    n.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1, "the queued run was dropped");
    assert!(!alive.load(Ordering::SeqCst), "the body was released");
    assert!(reaction.upgrade().is_none(), "the reaction is gone");
    n.set(2).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    drop(hub_writer);
}

/// Disposes `vm` from a hub observer of the announcement of `n`: the run of
/// `vm`'s effect that the same write queued comes after it.
fn hub_dispose_writer(vm: &ComponentVm) -> crate::Subscription {
    vm.hub().subscribe(with!(vm => move |message| {
        if let Message::PropertyChanged(change) = message {
            if change.property_name == "n" {
                vm.dispose().unwrap();
            }
        }
    }))
}

#[test]
fn a_dispose_hook_and_a_cleanup_see_the_members_and_the_reactions_in_order() {
    // R13.3 steps 2 and 6: the member is disposed between the teardowns and
    // the owner's dispose hook
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    owner
        .reactive()
        .while_constructed(with!(member, log => move || {
            let (member, log) = (member.clone(), log.clone());
            Some(Box::new(move || log.push(format!("teardown:{:?}", member.status()))) as Cleanup)
        }))
        .detach();
    owner.on_dispose(with!(member, log => move || {
        log.push(format!("hook:{:?}", member.status()));
        Ok(())
    }));
    owner.construct().unwrap();
    owner.dispose().unwrap();
    assert_eq!(log.take(), ["teardown:Constructed", "hook:Disposed"]);
    assert!(member.disposal_started());
}

#[test]
fn a_reaction_that_never_started_does_not_start_once_the_disposal_started() {
    // R13.3 step 1: from the disposal start no reaction runs, starts or
    // registers, also one that was idle (here a restart after a rollback and
    // the construct starts are driven directly)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    super::reactions::logging(&vm.reactive(), "idle", &n, &log).detach();
    vm.core.start_reactive_disposal();
    crate::reactive::after_status_delivery(
        &vm.core,
        ConstructionStatus::Destructing,
        ConstructionStatus::Constructed,
    );
    crate::reactive::start_constructed_reactions(&vm.core).unwrap_or_else(|_| panic!());
    assert!(log.take().is_empty());
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_cleanup_that_disposes_its_view_model_during_a_reconstruct_ends_it() {
    // R13.2 step 3 on the reconstruct without walks: no destruct hook, and
    // the admission finishes the disposal
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    vm.reactive()
        .while_constructed(with!(vm, log => move || {
            let (vm, log) = (vm.clone(), log.clone());
            Some(Box::new(move || {
                log.push("teardown");
                vm.dispose().unwrap();
            }) as Cleanup)
        }))
        .detach();
    vm.on_destruct(with!(log => move || {
        log.push("destruct");
        Ok(())
    }));
    vm.on_dispose(with!(log => move || {
        log.push("dispose");
        Ok(())
    }));
    vm.construct().unwrap();
    vm.reconstruct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(log.take(), ["teardown", "dispose"]);
}

#[test]
fn the_graph_release_lets_go_of_a_computed_that_was_never_evaluated() {
    // R17.1, R17.2: the view-model no longer holds the getter, which its
    // handle keeps for its reads (R5.6)
    let _serial = serial();
    let vm = ComponentVm::new("never_activated");
    let label = vm
        .reactive()
        .computed(
            "label",
            with!(vm => move || format!("{:?}", untracked(|| vm.status()))),
        )
        .unwrap();
    let core = vm.core.downgrade();
    vm.dispose().unwrap();
    assert_eq!(label.get(), "Disposed");
    drop((vm, label));
    assert!(core.upgrade().is_none());
}
