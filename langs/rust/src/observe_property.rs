//! Typed value stream of one view-model property (spec/05 §2.4, ADR-0335).
//!
//! Each subscription attaches to the source's VM-local property-change stream,
//! reads the property, and emits that value before `subscribe` returns. Later
//! notifications of the same name read the property again and emit a value only
//! when it differs from the subscription's baseline.

use crate::aggregate_change_stream::ObservablePropertySource;
use crate::{
    catch_unwind, lock, resume_unwind, Arc, AssertUnwindSafe, AtomicBool, Mutex, Ordering,
    PropertyChangedSubscription,
};

type Getter<S, T> = Arc<dyn Fn(&S) -> T + Send + Sync + 'static>;
type Equality<T> = Arc<dyn Fn(&T, &T) -> bool + Send + Sync + 'static>;
type Handler<T> = Arc<dyn Fn(T) + Send + Sync + 'static>;
type Completion = Arc<dyn Fn() + Send + Sync + 'static>;

/// What every subscription of one observable shares.
struct Definition<S, T> {
    source: S,
    property_name: String,
    get: Getter<S, T>,
    equal: Equality<T>,
}

/// The baseline of one subscription.
struct Baseline<T> {
    /// The last value this subscription emitted, or `None` before its first read.
    value: Option<T>,
    /// Counts the baseline writes, so a failed delivery restores the earlier
    /// baseline only when no later write has replaced its own.
    generation: u64,
    /// Set when the source's stream completes; a completed subscription reads
    /// and emits nothing.
    completed: bool,
}

/// One subscription: its handler, its completion and its own baseline.
struct Delivery<S, T> {
    definition: Arc<Definition<S, T>>,
    handler: Handler<T>,
    completion: Completion,
    /// Cleared by [`PropertyValueSubscription::dispose`].
    active: Arc<AtomicBool>,
    baseline: Mutex<Baseline<T>>,
}

impl<S, T> Delivery<S, T>
where
    S: Send + Sync + 'static,
    T: Clone + Send + 'static,
{
    fn property_changed(&self, property_name: &str) {
        if property_name == self.definition.property_name.as_str() {
            self.read_and_deliver();
        }
    }

    fn read_and_deliver(&self) {
        if !self.is_open() {
            return;
        }
        // A panic here leaves the baseline untouched. During a notification the
        // stream isolates it; from `subscribe` it propagates after detaching.
        let value = (self.definition.get)(&self.definition.source);
        self.deliver(value);
    }

    fn is_open(&self) -> bool {
        self.active.load(Ordering::SeqCst) && !lock(&self.baseline).completed
    }

    /// Emits `value` when it differs from the baseline and makes it the new
    /// baseline. A handler that panics restores the earlier baseline and
    /// resumes the panic.
    fn deliver(&self, value: T) {
        let (previous, generation) = {
            let mut baseline = lock(&self.baseline);
            if baseline.completed || !self.active.load(Ordering::SeqCst) {
                return;
            }
            if baseline
                .value
                .as_ref()
                .is_some_and(|current| (self.definition.equal)(current, &value))
            {
                return;
            }
            baseline.generation += 1;
            let previous = baseline.value.replace(value.clone());
            (previous, baseline.generation)
        };
        let result = catch_unwind(AssertUnwindSafe(|| (self.handler)(value)));
        if let Err(payload) = result {
            let mut baseline = lock(&self.baseline);
            if baseline.generation == generation {
                baseline.value = previous;
            }
            drop(baseline);
            resume_unwind(payload);
        }
    }

    fn complete(&self) {
        lock(&self.baseline).completed = true;
        (self.completion)();
    }
}

/// A configured observable view of one property of a view-model.
///
/// Built by [`observe_property`] or [`observe_property_with`]. Each
/// subscription keeps its own baseline.
pub struct PropertyValueObservable<S, T> {
    definition: Arc<Definition<S, T>>,
}

impl<S, T> PropertyValueObservable<S, T>
where
    S: ObservablePropertySource + Send + Sync + 'static,
    T: Clone + Send + 'static,
{
    /// Subscribes to the property's values. The current value is emitted
    /// before this returns; later changes are emitted on the thread that
    /// publishes them.
    pub fn subscribe<F>(&self, handler: F) -> PropertyValueSubscription
    where
        F: Fn(T) + Send + Sync + 'static,
    {
        self.subscribe_with_completion(handler, || {})
    }

    /// Subscribes to values and receives one callback when the source's
    /// VM-local stream completes on disposal. A subscription made after
    /// disposal receives the callback at once and no value.
    pub fn subscribe_with_completion<F, C>(
        &self,
        handler: F,
        completion: C,
    ) -> PropertyValueSubscription
    where
        F: Fn(T) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        let active = Arc::new(AtomicBool::new(true));
        let delivery = Arc::new(Delivery {
            definition: Arc::clone(&self.definition),
            handler: Arc::new(handler),
            completion: Arc::new(completion),
            active: Arc::clone(&active),
            baseline: Mutex::new(Baseline {
                value: None,
                generation: 0,
                completed: false,
            }),
        });
        let on_change = Arc::clone(&delivery);
        let on_complete = Arc::clone(&delivery);
        let registration = self
            .definition
            .source
            .property_changed()
            .subscribe_with_completion(
                move |name| on_change.property_changed(name),
                move || on_complete.complete(),
            );
        let subscription = PropertyValueSubscription {
            registration: Some(registration),
            active,
        };
        let initial = catch_unwind(AssertUnwindSafe(|| delivery.read_and_deliver()));
        if let Err(payload) = initial {
            drop(subscription);
            resume_unwind(payload);
        }
        subscription
    }
}

/// A disposable registration on a [`PropertyValueObservable`].
///
/// Dropping it detaches the subscription, as [`dispose`](Self::dispose) does.
pub struct PropertyValueSubscription {
    registration: Option<PropertyChangedSubscription>,
    active: Arc<AtomicBool>,
}

impl PropertyValueSubscription {
    /// Detaches this subscription; repeated calls are no-ops.
    pub fn dispose(&mut self) {
        self.active.store(false, Ordering::SeqCst);
        self.registration = None;
    }
}

impl Drop for PropertyValueSubscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Observes `property_name` of `source`, comparing values with `PartialEq`.
///
/// `property_name` is the flavor's name for the property, as the VM-local
/// stream publishes it. `get` reads the property; it runs only for notifications
/// of that name.
pub fn observe_property<S, T, G>(
    source: &S,
    property_name: &str,
    get: G,
) -> PropertyValueObservable<S, T>
where
    S: ObservablePropertySource + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + 'static,
    G: Fn(&S) -> T + Send + Sync + 'static,
{
    observe_property_with(source, property_name, get, |current: &T, next: &T| {
        current == next
    })
}

/// Observes `property_name` of `source`, comparing values with `equal`.
///
/// Behaves as [`observe_property`], with `equal(baseline, next)` deciding
/// whether a read is a change.
pub fn observe_property_with<S, T, G, E>(
    source: &S,
    property_name: &str,
    get: G,
    equal: E,
) -> PropertyValueObservable<S, T>
where
    S: ObservablePropertySource + Clone + Send + Sync + 'static,
    T: Clone + Send + 'static,
    G: Fn(&S) -> T + Send + Sync + 'static,
    E: Fn(&T, &T) -> bool + Send + Sync + 'static,
{
    PropertyValueObservable {
        definition: Arc::new(Definition {
            source: source.clone(),
            property_name: property_name.to_owned(),
            get: Arc::new(get),
            equal: Arc::new(equal),
        }),
    }
}
