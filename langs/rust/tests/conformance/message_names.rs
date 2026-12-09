//! Property-change messages share the sender name and borrow literal property
//! names (#2501). These tests check the representation of those two fields.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use vmx::{ComponentVm, Message, MessageHub, NullDispatcher};

#[test]
fn property_messages_of_one_vm_share_the_sender_name() {
    let hub = MessageHub::new();
    let recorder = hub.record(16);
    let vm = ComponentVm::with_model("vm", 1, hub.clone(), NullDispatcher::new());

    vm.notify_property_changed("value");
    vm.notify_property_changed("value");

    let names: Vec<Arc<str>> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.sender_name),
            _ => None,
        })
        .collect();
    assert_eq!(names.len(), 2);
    assert_eq!(&*names[0], "vm");
    assert!(Arc::ptr_eq(&names[0], &names[1]));
}

#[test]
fn a_literal_property_name_is_borrowed() {
    let hub = MessageHub::new();
    let recorder = hub.record(16);
    let vm = ComponentVm::with_model("vm", 1, hub.clone(), NullDispatcher::new());

    vm.notify_property_changed("value");

    let names: Vec<Cow<'static, str>> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.property_name),
            _ => None,
        })
        .collect();
    assert_eq!(names.len(), 1);
    assert!(matches!(names[0], Cow::Borrowed("value")));
}

#[test]
fn a_string_property_name_arrives_unchanged() {
    let hub = MessageHub::new();
    let recorder = hub.record(16);
    let vm = ComponentVm::with_model("vm", 1, hub.clone(), NullDispatcher::new());
    let local = Arc::new(Mutex::new(Vec::new()));
    let local_log = local.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        local_log.lock().unwrap().push(name.to_string());
    });

    vm.notify_property_changed(String::from("dynamic_name"));

    let hub_names: Vec<String> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.property_name.into_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(hub_names, ["dynamic_name"]);
    assert_eq!(*local.lock().unwrap(), ["dynamic_name"]);
}
