//! Typed value stream of one view-model property (spec/05 §2.4, ADR-0335).
//!
//! Each subscription attaches to the source's VM-local property-change stream,
//! reads the property, and emits that value before `subscribe` returns. Later
//! notifications of the same name read the property again and emit a value only
//! when it differs from the subscription's baseline.

use crate::aggregate_change_stream::ObservablePropertySource;
use crate::{
    catch_unwind, lock, resume_unwind, Arc, AssertUnwindSafe, AtomicBool, Mutex, Ordering,
    PropertyChangedSubscription, VecDeque,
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

/// The state of one subscription.
struct Progress<T> {
    /// The value of the last accepted read that changed it, or `None` before
    /// the first read.
    baseline: Option<T>,
    /// Counts the baseline writes, so a failed delivery restores the earlier
    /// baseline only when no later write has replaced its own.
    generation: u64,
    /// Counts the accepted reads.
    accepted: u64,
    /// Notifications whose read is not finished.
    reading: usize,
    /// The property was announced before the first read finished.
    announced_early: bool,
    /// The accepted values that wait for delivery, in order.
    queue: VecDeque<Queued<T>>,
    delivering: bool,
    /// The source completed during a read, so the subscription completes after
    /// its value.
    completing: bool,
    /// Set when the subscription completes; it reads and accepts nothing more.
    ended: bool,
    /// The completion waits behind the queued values.
    completion_due: bool,
}

impl<T> Default for Progress<T> {
    fn default() -> Self {
        Self {
            baseline: None,
            generation: 0,
            accepted: 0,
            reading: 0,
            announced_early: false,
            queue: VecDeque::new(),
            delivering: false,
            completing: false,
            ended: false,
            completion_due: false,
        }
    }
}

impl<T: Clone> Progress<T> {
    /// Makes `value` the baseline and queues it.
    fn accept(&mut self, value: &mut Option<T>) {
        let Some(value) = value.take() else { return };
        self.generation += 1;
        self.queue.push_back(Queued {
            previous: self.baseline.replace(value.clone()),
            value,
            generation: self.generation,
        });
    }

    /// Ends one read. The last one ends the subscription when the source
    /// completed meanwhile.
    fn finish_read(&mut self) {
        self.reading -= 1;
        if self.completing && self.reading == 0 {
            self.ended = true;
            self.completion_due = true;
        }
    }
}

/// An accepted value, with the baseline that it replaced.
struct Queued<T> {
    value: T,
    previous: Option<T>,
    generation: u64,
}

/// One subscription: its handler, its completion and its own state.
///
/// A read is accepted only if no other read was accepted since it began; else
/// the property is read again. Each accepted read therefore began after the one
/// before it ended, so the values are queued in the order in which the property
/// had them. One thread at a time delivers the queue. `progress` is not locked
/// while the getter or a handler runs; the equality runs under it.
struct Delivery<S, T> {
    definition: Arc<Definition<S, T>>,
    handler: Handler<T>,
    completion: Completion,
    /// Cleared by [`PropertyValueSubscription::dispose`].
    active: Arc<AtomicBool>,
    progress: Mutex<Progress<T>>,
}

type Panic = Box<dyn std::any::Any + Send>;

/// The generation of the first value of a subscription.
const BASELINE: u64 = 1;

impl<S, T> Delivery<S, T>
where
    S: Send + Sync + 'static,
    T: Clone + Send + 'static,
{
    /// Reads the property and delivers it as the baseline. A panic of the
    /// getter or of the handler resumes here.
    fn deliver_baseline(&self) {
        if !self.is_active() || lock(&self.progress).ended {
            return;
        }
        let mut value = Some(self.read());
        let announced_early = {
            let mut progress = lock(&self.progress);
            if progress.ended {
                return;
            }
            progress.accept(&mut value);
            progress.delivering = true;
            if progress.announced_early {
                progress.reading += 1;
            }
            progress.announced_early
        };
        if let Err((BASELINE, payload)) = self.deliver() {
            resume_unwind(payload);
        }
        if announced_early {
            self.read_change();
        }
    }

    fn property_changed(&self, property_name: &str) {
        if property_name != self.definition.property_name.as_str() {
            return;
        }
        {
            let mut progress = lock(&self.progress);
            if progress.generation < BASELINE {
                progress.announced_early = true;
                return;
            }
            progress.reading += 1;
        }
        self.read_change();
    }

    /// Reads the property for one notification, which `reading` counts already.
    /// A panic of the getter or of the equality keeps the baseline and resumes,
    /// and the property-change stream isolates it.
    fn read_change(&self) {
        let mut panic = None;
        loop {
            let accepted = {
                let progress = lock(&self.progress);
                if progress.ended || !self.is_active() {
                    return;
                }
                progress.accepted
            };
            let mut value = match catch_unwind(AssertUnwindSafe(|| self.read())) {
                Ok(value) => Some(value),
                Err(payload) => {
                    panic = Some(payload);
                    None
                }
            };
            // Declared after `value`, so a value that is not accepted drops
            // after the lock is released.
            let mut progress = lock(&self.progress);
            if progress.ended {
                return;
            }
            if let Some(next) = value.as_ref() {
                if progress.accepted != accepted {
                    continue;
                }
                progress.accepted += 1;
                let equal = &self.definition.equal;
                match catch_unwind(AssertUnwindSafe(|| {
                    let baseline = progress.baseline.as_ref();
                    baseline.is_some_and(|baseline| equal(baseline, next))
                })) {
                    Ok(true) => {}
                    Ok(false) => progress.accept(&mut value),
                    Err(payload) => panic = Some(payload),
                }
            }
            progress.finish_read();
            let claimed = !std::mem::replace(&mut progress.delivering, true);
            drop(progress);
            if claimed {
                if let Err((_, payload)) = self.deliver() {
                    panic.get_or_insert(payload);
                }
            }
            break;
        }
        if let Some(payload) = panic {
            resume_unwind(payload);
        }
    }

    fn read(&self) -> T {
        (self.definition.get)(&self.definition.source)
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Delivers the queued values and then the completion. The caller claimed
    /// `delivering`. A handler that panics restores the earlier baseline when
    /// no later value was accepted. The first panic is returned with the
    /// generation of its value. A panic on the baseline ends the subscription.
    fn deliver(&self) -> Result<(), (u64, Panic)> {
        let mut outcome = Ok(());
        loop {
            let next = {
                let mut progress = lock(&self.progress);
                match progress.queue.pop_front() {
                    Some(next) => Some(next),
                    None if progress.completion_due => {
                        progress.completion_due = false;
                        None
                    }
                    None => {
                        progress.delivering = false;
                        return outcome;
                    }
                }
            };
            if !self.is_active() {
                continue;
            }
            let Some(next) = next else {
                (self.completion)();
                continue;
            };
            let Queued {
                value,
                mut previous,
                generation,
            } = next;
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| (self.handler)(value))) {
                let mut progress = lock(&self.progress);
                if generation == BASELINE {
                    progress.ended = true;
                    return Err((generation, payload));
                }
                if progress.generation == generation {
                    std::mem::swap(&mut progress.baseline, &mut previous);
                }
                drop(progress);
                if outcome.is_ok() {
                    outcome = Err((generation, payload));
                }
            }
        }
    }

    fn complete(&self) {
        {
            let mut progress = lock(&self.progress);
            if progress.reading > 0 {
                progress.completing = true;
                return;
            }
            progress.ended = true;
            progress.completion_due = true;
            if std::mem::replace(&mut progress.delivering, true) {
                return;
            }
        }
        if let Err((_, payload)) = self.deliver() {
            resume_unwind(payload);
        }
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
    /// before this returns; later changes are emitted on a thread that
    /// publishes one.
    ///
    /// The property can change on more than one thread. A subscription calls
    /// `handler` for one value at a time and never with an older value after a
    /// newer one. It can skip a value that a newer one replaced (ADR-0478).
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
            progress: Mutex::default(),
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
        let initial = catch_unwind(AssertUnwindSafe(|| delivery.deliver_baseline()));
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
