//! A `T::clone` of an `AsyncResourceVm` value may read the VM (#1925). The
//! reads copy the value's handle under the machine lock and clone it after the
//! lock is released.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use vmx::{AsyncResourceState, AsyncResourceStatus, AsyncResourceVm};

use super::bounded_wait::within_timeout;

type Hook = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// A value whose `Clone` takes its hook out of the slot (so it fires once)
/// and runs it.
struct Probing {
    id: u32,
    hook: Hook,
}

impl Clone for Probing {
    fn clone(&self) -> Self {
        let hook = self.hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        Self {
            id: self.id,
            hook: Arc::clone(&self.hook),
        }
    }
}

/// A loaded VM whose value's first `Clone` runs `on_clone`.
fn loaded(on_clone: Hook) -> AsyncResourceVm<Probing> {
    let vm = AsyncResourceVm::new("resource", move |_| {
        Ok(Probing {
            id: 7,
            hook: Arc::clone(&on_clone),
        })
    });
    vm.construct().unwrap();
    vm.load_async().join().unwrap().unwrap();
    vm
}

/// Arms a hook on the value's `Clone` that reads the VM through a clone of it.
fn arm_reader(vm: &AsyncResourceVm<Probing>, seen: Arc<Mutex<bool>>) -> Hook {
    let hook: Hook = Arc::new(Mutex::new(None));
    let reader = vm.clone();
    *hook.lock().unwrap() = Some(Arc::new(move || {
        assert_eq!(reader.resource_status(), AsyncResourceStatus::Ready);
        *seen.lock().unwrap() = true;
    }));
    hook
}

#[test]
fn async_resource_value_clone_may_read_the_vm() {
    let seen = Arc::new(Mutex::new(false));
    let hook: Hook = Arc::new(Mutex::new(None));
    let vm = loaded(Arc::clone(&hook));
    *hook.lock().unwrap() = arm_reader(&vm, Arc::clone(&seen)).lock().unwrap().take();

    let reader = vm.clone();
    let value = within_timeout(
        "AsyncResourceVm::value",
        Duration::from_secs(5),
        move || reader.value(),
    );

    let value = value.expect("the value is ready");
    assert_eq!(value.id, 7);
    assert!(*seen.lock().unwrap(), "the clone read the VM");
}

#[test]
fn async_resource_state_clone_may_read_the_vm() {
    let seen = Arc::new(Mutex::new(false));
    let hook: Hook = Arc::new(Mutex::new(None));
    let vm = loaded(Arc::clone(&hook));
    *hook.lock().unwrap() = arm_reader(&vm, Arc::clone(&seen)).lock().unwrap().take();

    let reader = vm.clone();
    let state = within_timeout(
        "AsyncResourceVm::state",
        Duration::from_secs(5),
        move || reader.state(),
    );

    match state {
        AsyncResourceState::Ready { value } => assert_eq!(value.id, 7),
        _ => panic!("expected the Ready state"),
    }
    assert!(*seen.lock().unwrap(), "the clone read the VM");
}
