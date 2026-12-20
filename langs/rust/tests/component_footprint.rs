//! Allocation and size budget for a component's command set (#2504).
//!
//! The counting allocator counts only on the measuring thread, inside
//! `allocations_during`, so other threads of the test process do not change
//! the result (#2975). The allocator is global, so this binary holds one test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use vmx::{ComponentVm, MessageHub, NullDispatcher, NullMessageHub, RelayCommand};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // True only on the measuring thread, inside `allocations_during`.
    static MEASURING: Cell<bool> = const { Cell::new(false) };
}

fn measuring() -> bool {
    MEASURING.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: forwards every call to the system allocator and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if measuring() {
            ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
            LIVE_BYTES.fetch_add(layout.size(), Ordering::SeqCst);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if measuring() {
            LIVE_BYTES.fetch_sub(layout.size(), Ordering::SeqCst);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations_during<T>(build: impl FnOnce() -> T) -> (T, usize, usize) {
    let allocations = ALLOCATIONS.load(Ordering::SeqCst);
    let live = LIVE_BYTES.load(Ordering::SeqCst);
    MEASURING.with(|flag| flag.set(true));
    let value = build();
    MEASURING.with(|flag| flag.set(false));
    (
        value,
        ALLOCATIONS.load(Ordering::SeqCst) - allocations,
        LIVE_BYTES.load(Ordering::SeqCst).saturating_sub(live),
    )
}

#[test]
fn component_footprint_meets_the_budget() {
    assert!(
        std::mem::size_of::<ComponentVm<u64>>() <= 128,
        "ComponentVm<u64> is {} B",
        std::mem::size_of::<ComponentVm<u64>>()
    );

    // A second thread allocates while the first window is open; its
    // allocations must not count.
    let stop = Arc::new(AtomicBool::new(false));
    let other_thread_allocations = Arc::new(AtomicUsize::new(0));
    let other_thread = {
        let stop = Arc::clone(&stop);
        let made = Arc::clone(&other_thread_allocations);
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                drop(std::hint::black_box(Box::new(0u64)));
                made.fetch_add(1, Ordering::SeqCst);
            }
        })
    };

    let (vm, allocations, live) = allocations_during(|| {
        let vm =
            ComponentVm::with_model("unit", 0u64, NullMessageHub::hub(), NullDispatcher::new());
        let seen = other_thread_allocations.load(Ordering::SeqCst);
        while other_thread_allocations.load(Ordering::SeqCst) < seen + 32 {
            std::thread::yield_now();
        }
        vm
    });
    stop.store(true, Ordering::SeqCst);
    other_thread.join().unwrap();
    assert!(
        allocations <= 20,
        "with_model made {allocations} allocations (budget 20)"
    );
    assert!(
        live <= 2_500,
        "a component keeps {live} B live (budget 2,500)"
    );
    eprintln!("footprint: with_model made {allocations} allocations and keeps {live} B live");
    drop(vm);

    // A command whose hub was never read raises without allocating.
    let command = RelayCommand::noop();
    let (_, raise_allocations, _) = allocations_during(|| {
        for _ in 0..1_000 {
            command.raise_can_execute_changed();
        }
    });
    eprintln!("footprint: 1000 raises of an unread command made {raise_allocations} allocations");
    assert!(
        raise_allocations <= 1,
        "raising an unread command's hub allocates ({raise_allocations} in 1000 raises)"
    );
    let _ = MessageHub::new();
}
