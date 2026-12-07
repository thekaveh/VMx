//! A hook, a composite selector or callback, or an async dispose hook that
//! captures its own view-model releases the capture when disposal completes
//! (ADR-0289, #1605).

use std::sync::Arc;

use vmx::{AsyncResourceVm, ComponentVm, CompositeVm, MessageHub, NullDispatcher, VmxResult};

#[test]
fn component_on_construct_capture_is_released() {
    let token = Arc::new(0u8);
    let vm = ComponentVm::with_model("probe", 0u8, MessageHub::new(), NullDispatcher::new());
    let captured_vm = vm.clone();
    let captured_token = Arc::clone(&token);
    vm.on_construct(move || {
        let _ = (captured_vm.status(), &captured_token);
        Ok(())
    });
    vm.construct().unwrap();
    vm.dispose().unwrap();
    drop(vm);

    assert_eq!(Arc::strong_count(&token), 1);
}

#[test]
fn composite_callbacks_capture_is_released() {
    let token = Arc::new(0u8);
    let composite = CompositeVm::<ComponentVm<u8>>::with_services(
        "c",
        MessageHub::new(),
        NullDispatcher::new(),
    );
    let captured_composite = composite.clone();
    let captured_token = Arc::clone(&token);
    composite.on_current_changed(move |_| {
        let _ = (captured_composite.status(), &captured_token);
    });
    let captured_composite = composite.clone();
    let captured_token = Arc::clone(&token);
    composite.set_current_selector(move |_| {
        let _ = (captured_composite.status(), &captured_token);
        None
    });
    composite.construct().unwrap();
    composite.dispose().unwrap();
    drop(composite);

    assert_eq!(Arc::strong_count(&token), 1);
}

#[test]
fn async_resource_on_dispose_capture_is_released() {
    let token = Arc::new(0u8);
    let resource = AsyncResourceVm::new("resource", |_| -> VmxResult<i32> { Ok(1) });
    let captured_resource = resource.clone();
    let captured_token = Arc::clone(&token);
    resource.on_dispose(move || {
        let _ = (captured_resource.status(), &captured_token);
        Ok(())
    });
    resource.dispose().unwrap();
    drop(resource);

    assert_eq!(Arc::strong_count(&token), 1);
}

#[test]
fn setters_after_dispose_keep_nothing() {
    let token = Arc::new(0u8);

    let vm = ComponentVm::with_model("probe", 0u8, MessageHub::new(), NullDispatcher::new());
    vm.dispose().unwrap();
    let captured_vm = vm.clone();
    let captured_token = Arc::clone(&token);
    vm.on_construct(move || {
        let _ = (captured_vm.status(), &captured_token);
        Ok(())
    });
    drop(vm);
    assert_eq!(Arc::strong_count(&token), 1);

    let composite = CompositeVm::<ComponentVm<u8>>::with_services(
        "c",
        MessageHub::new(),
        NullDispatcher::new(),
    );
    composite.dispose().unwrap();
    let captured_composite = composite.clone();
    let captured_token = Arc::clone(&token);
    composite.on_current_changed(move |_| {
        let _ = (captured_composite.status(), &captured_token);
    });
    let captured_composite = composite.clone();
    let captured_token = Arc::clone(&token);
    composite.set_current_selector(move |_| {
        let _ = (captured_composite.status(), &captured_token);
        None
    });
    drop(composite);
    assert_eq!(Arc::strong_count(&token), 1);

    let resource = AsyncResourceVm::new("resource", |_| -> VmxResult<i32> { Ok(1) });
    resource.dispose().unwrap();
    let captured_resource = resource.clone();
    let captured_token = Arc::clone(&token);
    resource.on_dispose(move || {
        let _ = (captured_resource.status(), &captured_token);
        Ok(())
    });
    drop(resource);
    assert_eq!(Arc::strong_count(&token), 1);
}
