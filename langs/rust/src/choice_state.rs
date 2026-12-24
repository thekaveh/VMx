//! One value among N, with a select command and one row per option.
//!
//! Spec: `spec/14-capabilities.md` §5; ADR-0449. The helper implements no
//! capability trait, owns no view-model and publishes nothing on a message hub.

use std::any::Any;
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::reactive::{mutation_or, Natives, OwnedCommand, ReadSource};
use crate::{
    finish_with_first_failure, lock, retain_first_failure, ReadOnlyValueStream, RelayCommandOf,
    ValueStream, ValueSubscription, VmxError, VmxResult,
};

/// The native nodes of [`ChoiceState`] (R15.1), outside the R15.1 table (#2168
/// adds the rows).
const CURRENT: &str = "current";
const OPTIONS: &str = "options";

type Label<T> = Arc<dyn Fn(&T) -> String + Send + Sync + 'static>;
type Enabled<T> = Arc<dyn Fn(&T) -> bool + Send + Sync + 'static>;

/// One option of a [`ChoiceState`]: a value and how to show it (spec/14 §5.3).
#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceOption<T> {
    /// The value, as it stands in [`ChoiceState::values`].
    pub value: T,
    /// The text of the option.
    pub label: String,
    /// `true` for the row of [`ChoiceState::current`].
    pub is_current: bool,
    /// [`ChoiceState::can_select`] of the value.
    pub is_enabled: bool,
    /// `true` for the row directly before the current one.
    pub is_before_current: bool,
    /// `true` for the row directly after the current one.
    pub is_after_current: bool,
}

/// Holds one current value among a fixed list of values, as a segmented control
/// or a group of option cards shows it (spec/14 §5, ADR-0449).
///
/// [`values`](Self::values) never changes, and [`current`](Self::current) is
/// always one of them. [`select`](Self::select) changes the current value and
/// emits it on [`current_changed`](Self::current_changed). It does nothing for
/// the current value, for a value that is not in the list, and for a value that
/// the `enabled` function rejects. [`options`](Self::options) gives one row for
/// each value, and [`select_command`](Self::select_command) runs `select`.
///
/// The helper does not observe what the `enabled` function reads. When that
/// changes, the owner calls
/// [`raise_can_execute_changed`](RelayCommandOf::raise_can_execute_changed) on
/// the select command and republishes its options property.
///
/// Clones share one choice, and the helper is `Send + Sync`. Values use their
/// own `PartialEq`. The label and `enabled` functions run with no lock held.
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::ChoiceState;
///
/// let range = ChoiceState::new(vec!["day", "week", "month"])
///     .unwrap()
///     .with_enabled(|value| *value != "month");
/// let seen = Arc::new(Mutex::new(Vec::new()));
/// let sink = Arc::clone(&seen);
/// let _subscription = range
///     .current_changed()
///     .subscribe(move |value| sink.lock().unwrap().push(value));
///
/// range.select_command().execute("week");
/// range.select("month");
/// assert_eq!(range.current(), "week");
/// assert_eq!(*seen.lock().unwrap(), vec!["week"]);
/// assert!(range.options()[0].is_before_current);
/// ```
#[derive(Clone)]
pub struct ChoiceState<T: Clone + PartialEq + Debug + Send + 'static> {
    core: Arc<ChoiceCore<T>>,
    /// The select command, built on its first read.
    command: Arc<Mutex<Option<RelayCommandOf<T>>>>,
}

/// The state that the command closures share. It does not hold the command, so
/// a cached command never keeps itself alive through its closures.
struct ChoiceCore<T: Clone + PartialEq + Debug + Send + 'static> {
    /// Never changes. The lock makes the core `Sync` for a value that is not.
    values: Mutex<Vec<T>>,
    selection: Mutex<Selection>,
    /// Counts the changes of `selection`. It is written under that lock and read
    /// by the emission check, which runs under the stream lock.
    revision: AtomicU64,
    label: Label<T>,
    enabled: Option<Enabled<T>>,
    changed: ValueStream<T>,
    /// Raises the select command on each value of `changed`.
    raise: Mutex<Option<ValueSubscription>>,
    natives: Natives,
}

struct Selection {
    /// The position of the current value in the list.
    current: usize,
    disposed: bool,
}

impl<T: Clone + PartialEq + Debug + Send + 'static> ChoiceState<T> {
    /// Creates a choice whose current value is the first of `values`. Its labels
    /// are the `Debug` text of the values, and the text itself for a `String` or
    /// `&'static str` value. Every value is enabled.
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::InvalidArgument`] when `values` is empty or holds a
    /// value twice.
    ///
    /// ```
    /// use vmx::{ChoiceState, VmxError};
    ///
    /// assert_eq!(ChoiceState::new(vec![1, 2]).unwrap().current(), 1);
    /// assert!(matches!(
    ///     ChoiceState::new(vec![1, 1]),
    ///     Err(VmxError::InvalidArgument(_))
    /// ));
    /// ```
    pub fn new(values: Vec<T>) -> VmxResult<Self> {
        if values.is_empty() {
            return Err(VmxError::InvalidArgument(
                "a ChoiceState needs at least one value".to_string(),
            ));
        }
        let distinct = (1..values.len()).all(|index| !values[..index].contains(&values[index]));
        if !distinct {
            return Err(VmxError::InvalidArgument(
                "the values of a ChoiceState must be distinct".to_string(),
            ));
        }
        Ok(Self::assemble(values, 0, Arc::new(default_label), None))
    }

    /// Returns a choice whose current value is `value`, which can be a disabled
    /// value.
    ///
    /// The result is a new choice: a clone of this one that was made before,
    /// its subscribers and its select command keep the old one. So call the
    /// `with_` methods before you share the choice.
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::InvalidArgument`] when `value` is not one of the
    /// values.
    ///
    /// ```
    /// use vmx::{ChoiceState, VmxError};
    ///
    /// let choice = ChoiceState::new(vec![1, 2]).unwrap();
    /// assert_eq!(choice.clone().with_initial(2).unwrap().current(), 2);
    /// assert!(matches!(
    ///     choice.with_initial(3),
    ///     Err(VmxError::InvalidArgument(_))
    /// ));
    /// ```
    pub fn with_initial(self, value: T) -> VmxResult<Self> {
        let values = self.values();
        let Some(current) = values.iter().position(|item| *item == value) else {
            return Err(VmxError::InvalidArgument(
                "the initial value of a ChoiceState must be one of its values".to_string(),
            ));
        };
        let core = &self.core;
        Ok(Self::assemble(
            values,
            current,
            Arc::clone(&core.label),
            core.enabled.clone(),
        ))
    }

    /// Returns a choice that takes the text of each option from `label`. The
    /// result is a new choice; see [`with_initial`](Self::with_initial).
    pub fn with_label(self, label: impl Fn(&T) -> String + Send + Sync + 'static) -> Self {
        let core = &self.core;
        Self::assemble(
            core.values(),
            lock(&core.selection).current,
            Arc::new(label),
            core.enabled.clone(),
        )
    }

    /// Returns a choice in which only the values that `enabled` accepts can be
    /// selected. The result is a new choice; see
    /// [`with_initial`](Self::with_initial).
    pub fn with_enabled(self, enabled: impl Fn(&T) -> bool + Send + Sync + 'static) -> Self {
        let core = &self.core;
        Self::assemble(
            core.values(),
            lock(&core.selection).current,
            Arc::clone(&core.label),
            Some(Arc::new(enabled)),
        )
    }

    fn assemble(
        values: Vec<T>,
        current: usize,
        label: Label<T>,
        enabled: Option<Enabled<T>>,
    ) -> Self {
        Self {
            core: Arc::new(ChoiceCore {
                changed: ValueStream::hot(values[current].clone()),
                values: Mutex::new(values),
                selection: Mutex::new(Selection {
                    current,
                    disposed: false,
                }),
                revision: AtomicU64::new(0),
                label,
                enabled,
                raise: Mutex::new(None),
                natives: Natives::default(),
            }),
            command: Arc::default(),
        }
    }

    /// Returns the values, in the order given to [`new`](Self::new). The list
    /// never changes.
    pub fn values(&self) -> Vec<T> {
        self.core.values()
    }

    /// Returns the selected value: always one of [`values`](Self::values). It
    /// stays readable after [`dispose`](Self::dispose).
    pub fn current(&self) -> T {
        self.core.natives.track(CURRENT);
        let current = lock(&self.core.selection).current;
        lock(&self.core.values)[current].clone()
    }

    /// Returns the hot stream of the new current value. It emits once for every
    /// effective change, replays nothing to a new subscriber, and completes on
    /// [`dispose`](Self::dispose).
    ///
    /// A subscriber may select while it receives a value: that value reaches
    /// every subscriber before the new one does. When two threads select, an
    /// older value is skipped when a newer change commits before it publishes, so
    /// the stream ends on the current value.
    pub fn current_changed(&self) -> ReadOnlyValueStream<T> {
        self.core.changed.clone().into()
    }

    /// Returns one row for each value, in order, computed on each call. The rows
    /// of one call describe one current value.
    pub fn options(&self) -> Vec<ChoiceOption<T>> {
        let core = &self.core;
        core.natives.track(OPTIONS);
        let current = lock(&core.selection).current;
        core.values()
            .into_iter()
            .enumerate()
            .map(|(index, value)| ChoiceOption {
                label: (core.label)(&value),
                is_current: index == current,
                is_enabled: core.can_select(&value),
                is_before_current: index + 1 == current,
                is_after_current: index == current + 1,
                value,
            })
            .collect()
    }

    /// Returns the command that runs [`select`](Self::select) when
    /// [`can_select`](Self::can_select) is `true` for its parameter.
    ///
    /// Every call returns a clone of the same command. This choice owns the
    /// command: [`dispose`](Self::dispose) disposes it, and callers must not.
    pub fn select_command(&self) -> RelayCommandOf<T> {
        // The lock orders the build against `dispose`: a command built after the
        // disposal is disposed at once, and one built before is in the cache
        // when `dispose` reads it.
        let mut cached = lock(&self.command);
        if let Some(command) = &*cached {
            return command.clone();
        }
        let core = &self.core;
        let (predicate_core, task_core) = (Arc::clone(core), Arc::clone(core));
        // A library command: its predicate runs untracked (R10.10). Its task is
        // shared, so an `execute` made by a subscriber runs at once.
        let command = RelayCommandOf::builder()
            .predicate(move |value| predicate_core.can_select(value))
            .shared_task(move |value| task_core.select(&value))
            .untracked_predicate()
            .build();
        if lock(&core.selection).disposed {
            // The getter may run inside an evaluation frame (R5.7).
            command.dispose_owned();
        } else {
            // The triggers of a command are message hubs, so a subscription to
            // the value stream raises this one. It holds the command's hub and
            // not the command, which would form a cycle.
            let raise = command.raiser();
            *lock(&core.raise) = Some(core.changed.subscribe(move |_| raise()));
        }
        *cached = Some(command.clone());
        command
    }

    /// Returns `true` when `value` is one of [`values`](Self::values) and is
    /// enabled, and `false` after [`dispose`](Self::dispose). The current value
    /// can be selected too: [`select`](Self::select) then does nothing.
    pub fn can_select(&self, value: &T) -> bool {
        self.core.can_select(value)
    }

    /// Makes `value` the current value and emits it. Does nothing when `value` is
    /// current already, when [`can_select`](Self::can_select) is `false` for it,
    /// or after [`dispose`](Self::dispose).
    pub fn select(&self, value: T) {
        self.core.select(&value);
    }

    /// Disposes the select command if it was read, then completes
    /// [`current_changed`](Self::current_changed). Both steps run, and the first
    /// panic resumes after them. [`current`](Self::current) keeps its value, and
    /// [`select`](Self::select) does nothing from then on. A second call does
    /// nothing.
    pub fn dispose(&self) {
        mutation_or("ChoiceState::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        let core = &self.core;
        {
            let mut selection = lock(&core.selection);
            if selection.disposed {
                return;
            }
            selection.disposed = true;
            // An emission check that runs after this point sees a newer revision.
            core.revision.fetch_add(1, Ordering::SeqCst);
        }
        core.natives.release();
        // The command stays cached, so a later read returns the same inert one.
        let command = lock(&self.command).clone();
        let mut first_failure = None;
        if let Some(command) = command {
            retain_first_failure(&mut first_failure, || {
                command.dispose();
                Ok(())
            });
        }
        retain_first_failure(&mut first_failure, || {
            core.changed.dispose();
            Ok(())
        });
        // Both steps return `Ok`, so only a captured panic can resume here.
        let _ = finish_with_first_failure(first_failure);
    }
}

impl<T: Clone + PartialEq + Debug + Send + 'static> ChoiceCore<T> {
    fn values(&self) -> Vec<T> {
        lock(&self.values).clone()
    }

    fn can_select(&self, value: &T) -> bool {
        self.selectable(value).is_some()
    }

    /// The position of `value` when it can be selected, and the list's own copy
    /// of it. The comparison and `enabled` are user code, so no lock is held.
    fn selectable(&self, value: &T) -> Option<(usize, T)> {
        if lock(&self.selection).disposed {
            return None;
        }
        let (index, value) = self
            .values()
            .into_iter()
            .enumerate()
            .find(|(_, item)| item == value)?;
        let enabled = self.enabled.as_ref().is_none_or(|enabled| enabled(&value));
        enabled.then_some((index, value))
    }

    fn select(&self, value: &T) {
        // R5.7, R16.7: a selection inside an evaluation frame is refused and
        // changes nothing.
        mutation_or("ChoiceState::select", (), || self.select_now(value));
    }

    fn select_now(&self, value: &T) {
        let Some((index, value)) = self.selectable(value) else {
            return;
        };
        let revision = {
            let mut selection = lock(&self.selection);
            // `enabled` may have selected this value or disposed the choice.
            if selection.disposed || selection.current == index {
                return;
            }
            selection.current = index;
            self.revision.fetch_add(1, Ordering::SeqCst) + 1
        };
        // R15.2: both nodes commit before the send delivers.
        self.natives.publish(&[CURRENT, OPTIONS], || {
            // A newer change has a higher revision, so this value is then stale.
            self.changed
                .send_if(value, || self.revision.load(Ordering::SeqCst) == revision);
        });
    }
}

impl<T: Clone + PartialEq + Debug + Send + 'static> ReadSource for ChoiceState<T> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.core
            .natives
            .track_read("ChoiceState", &[CURRENT, OPTIONS], name)
    }
}

/// The text itself for a string value, as in the other flavors, and the `Debug`
/// text of any other value.
fn default_label<T: Debug + 'static>(value: &T) -> String {
    let any: &dyn Any = value;
    if let Some(text) = any.downcast_ref::<&'static str>() {
        (*text).to_string()
    } else if let Some(text) = any.downcast_ref::<String>() {
        text.clone()
    } else {
        format!("{value:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::{lock, Arc, ChoiceState, Mutex};

    #[test]
    fn the_select_command_does_not_hold_the_command_cache_or_itself() {
        let choice = ChoiceState::new(vec![1, 2]).unwrap();
        let command = choice.select_command();
        assert_eq!(Arc::strong_count(&choice.command), 1);

        // The closures of the command share only the core.
        let core = Arc::downgrade(&choice.core);
        drop(choice);
        command.execute(2);
        assert_eq!(lock(&core.upgrade().unwrap().selection).current, 1);
        drop(command);
        assert!(core.upgrade().is_none(), "no cycle keeps the core");
    }

    #[test]
    fn the_command_still_raises_after_the_choice_is_dropped() {
        let choice = ChoiceState::new(vec![1, 2]).unwrap();
        let command = choice.select_command();
        let raises = Arc::new(Mutex::new(0));
        let sink = Arc::clone(&raises);
        let _raises = command
            .can_execute_changed()
            .subscribe(move |_| *lock(&sink) += 1);
        drop(choice);
        command.execute(2);
        assert_eq!(*lock(&raises), 1);
    }
}
