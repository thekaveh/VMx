//! Opt-in capability traits and reusable expansion state.
//!
//! Spec: `spec/14-capabilities.md`; ADR-0010, ADR-0057.

use super::{
    finish_with_first_failure, lock, retain_first_failure, Arc, AtomicBool, AtomicU64,
    ConstructionStatus, Message, MessageHub, Mutex, Ordering, RelayCommand, ValueStream, VmNode,
};
use crate::reactive::{mutation_or, Natives, ReadSource};
use crate::{MessageStream, ReadOnlyValueStream, VmxResult};

/// The native node of [`ExpandableState`] (R15.1).
const IS_EXPANDED: &str = "is_expanded";

/// Opt-in selection capability.
pub trait Selectable {
    /// Reports whether selection is currently admitted.
    fn can_select(&self) -> bool;
    /// Selects the receiver.
    fn select(&self);
}

/// Opt-in deselection capability.
pub trait Deselectable {
    /// Reports whether deselection is currently admitted.
    fn can_deselect(&self) -> bool;
    /// Deselects the receiver.
    fn deselect(&self);
}

/// Opt-in selection-toggle capability.
pub trait SelectionTogglable {
    /// Reports whether selection may be toggled.
    fn can_toggle_selection(&self) -> bool;
    /// Toggles the receiver's selection state.
    fn toggle_selection(&self);
}

/// Opt-in expansion capability.
pub trait Expandable {
    /// Reports whether expansion is currently admitted.
    fn can_expand(&self) -> bool;
    /// Reports whether the receiver is expanded.
    fn is_expanded(&self) -> bool;
    /// Expands the receiver.
    fn expand(&self);
}

/// Opt-in collapse capability.
pub trait Collapsible {
    /// Reports whether collapse is currently admitted.
    fn can_collapse(&self) -> bool;
    /// Collapses the receiver.
    fn collapse(&self);
}

/// Opt-in expansion-toggle capability.
pub trait ExpansionTogglable {
    /// Reports whether expansion may be toggled.
    fn can_toggle_expansion(&self) -> bool;
    /// Toggles the receiver's expansion state.
    fn toggle_expansion(&self);
}

/// Opt-in close capability.
pub trait Closable {
    /// Reports whether close is currently admitted.
    fn can_close(&self) -> bool;
    /// Closes the receiver.
    fn close(&self);
}

/// Opt-in search capability.
pub trait Searchable {
    /// Reports whether search is currently admitted.
    fn can_search(&self) -> bool;
    /// Returns the current search term.
    fn search_term(&self) -> String;
    /// Replaces the current search term.
    fn set_search_term(&self, term: String);
    /// Executes the current search.
    fn search(&self);
}

/// Opt-in approval capability.
pub trait Approvable {
    /// Reports whether approval is currently admitted.
    fn can_approve(&self) -> bool;
    /// Approves the receiver's current state.
    fn approve(&self);
}

/// Opt-in cancellation capability.
pub trait Cancelable {
    /// Reports whether cancellation is currently admitted.
    fn can_cancel(&self) -> bool;
    /// Cancels the receiver's current operation.
    fn cancel(&self);
}

/// Opt-in capability for saving typed items.
pub trait Savable<T> {
    /// Reports whether `item` may be saved.
    fn can_save(&self, item: &T) -> bool;
    /// Saves `item`.
    fn save(&self, item: T);
}

/// Opt-in capability for managing typed items.
pub trait Managable<T> {
    /// Reports whether `item` may be managed.
    fn can_manage(&self, item: &T) -> bool;
    /// Manages `item`.
    fn manage(&self, item: T);
}

/// Opt-in capability for creating a new item.
pub trait NewCreatable {
    /// Reports whether creation is currently admitted.
    fn can_create_new(&self) -> bool;
    /// Creates a new item.
    fn create_new(&self);
}

/// Opt-in capability for deleting typed items.
pub trait Deletable<T> {
    /// Reports whether `item` may be deleted.
    fn can_delete(&self, item: &T) -> bool;
    /// Deletes `item`.
    fn delete(&self, item: T);
}

/// Opt-in capability for updating typed items.
pub trait Updatable<T> {
    /// Reports whether `item` may be updated.
    fn can_update(&self, item: &T) -> bool;
    /// Updates `item`.
    fn update(&self, item: T);
}

/// Opt-in capability for deleting the current item.
pub trait CurrentDeletable {
    /// Reports whether the current item may be deleted.
    fn can_delete_current(&self) -> bool;
    /// Deletes the current item.
    fn delete_current(&self);
}

/// Opt-in capability for updating the current item.
pub trait CurrentUpdatable {
    /// Reports whether the current item may be updated.
    fn can_update_current(&self) -> bool;
    /// Updates the current item.
    fn update_current(&self);
}

/// Opt-in construction capability.
pub trait Constructable {
    /// Reports whether construction is currently admitted.
    fn can_construct(&self) -> bool;
    /// Constructs the receiver.
    fn construct(&self);
}

/// Opt-in destruction capability.
pub trait Destructable {
    /// Reports whether destruction is currently admitted.
    fn can_destruct(&self) -> bool;
    /// Destructs the receiver.
    fn destruct(&self);
}

/// Opt-in reconstruction capability.
pub trait Reconstructable {
    /// Reports whether reconstruction is currently admitted.
    fn can_reconstruct(&self) -> bool;
    /// Reconstructs the receiver.
    ///
    /// This method discards the result of each destruct and construct call
    /// that it makes, also of the construct that a settle callback runs after
    /// a background destruct settles. Thus it returns no admission error and
    /// no synchronous hook error. When the destruct call fails, it returns
    /// without a construct. A background hook failure still goes to the
    /// `background_errors` stream of the node type, also when this method
    /// started the transition.
    ///
    /// To receive these errors, call the inherent `reconstruct()` method of
    /// the concrete type, for example
    /// [`ComponentVm::reconstruct`](crate::ComponentVm::reconstruct),
    /// [`CompositeVm::reconstruct`](crate::CompositeVm::reconstruct) or
    /// [`GroupVm::reconstruct`](crate::GroupVm::reconstruct). The inherent
    /// method returns a destruct error and a synchronous construct error. A
    /// construct that waits for a background child sends its error to the
    /// type's `background_errors` stream.
    fn reconstruct(&self);
}

/// A shared, thread-safe predicate stored by [`Filterable`].
pub type FilterPredicate<T> = Arc<dyn Fn(&T) -> bool + Send + Sync>;

/// Opt-in filtering capability over typed items.
///
/// Core VM types do not implement filtering unless a wrapper opts in:
///
/// ```compile_fail
/// use vmx::{ComponentVm, Filterable};
///
/// fn requires_filterable<T: Filterable<&'static str>>(_: &T) {}
/// requires_filterable(&ComponentVm::new("component"));
/// ```
///
/// ```compile_fail
/// use vmx::{ComponentVm, CompositeVm, Filterable};
///
/// fn requires_filterable<T: Filterable<&'static str>>(_: &T) {}
/// requires_filterable(&CompositeVm::<ComponentVm<&'static str>>::new("composite"));
/// ```
pub trait Filterable<T> {
    /// Returns the current predicate, or `None` when filtering is cleared.
    fn filter(&self) -> Option<FilterPredicate<T>>;
    /// Replaces or clears the current predicate.
    fn set_filter(&mut self, filter: Option<FilterPredicate<T>>);
    /// Reports whether filtering is currently admitted.
    fn can_filter(&self) -> bool;
}

/// Opt-in finite-page navigation capability.
pub trait Pageable {
    /// Returns the maximum number of items exposed by one page.
    fn page_size(&self) -> usize;
    /// Changes the maximum number of items exposed by one page.
    fn set_page_size(&self, page_size: usize);
    /// Returns the current zero-based page index.
    fn current_page_index(&self) -> usize;
    /// Selects a zero-based page index, clamped to the available range.
    fn set_current_page_index(&self, index: usize);
    /// Returns the number of available pages.
    fn page_count(&self) -> usize;
    /// Reports whether finite paging is enabled.
    fn is_paging_enabled(&self) -> bool;
    /// Moves to the first page.
    fn move_to_first_page(&self);
    /// Moves to the previous page.
    fn move_to_previous_page(&self);
    /// Moves to the next page.
    fn move_to_next_page(&self);
    /// Moves to the last page.
    fn move_to_last_page(&self);
}

#[derive(Clone, Default)]
/// Reusable expansion state with a hot change-notification hub, a typed
/// [`expansion_changes`](ExpandableState::expansion_changes) stream, and the
/// matching expand, collapse and toggle commands.
///
/// Clones share the state, the hub, the stream and the commands. Each command is built on
/// its first read (ADR-0159), so a state whose commands are never read holds no
/// trigger subscriptions, and [`ExpandableState::dispose`] creates none.
///
/// ```
/// use vmx::{Command, ExpandableState};
///
/// let state = ExpandableState::new();
/// let toggle = state.toggle_expansion_command();
///
/// toggle.execute();
/// assert!(state.is_expanded());
///
/// state.dispose();
/// assert!(!toggle.can_execute());
/// ```
pub struct ExpandableState {
    core: ExpansionCore,
    commands: Arc<Mutex<ExpansionCommands>>,
}

/// The state that the command closures share. It does not hold the command
/// cache, so a cached command never keeps itself alive through its closures.
#[derive(Clone)]
struct ExpansionCore {
    expanded: Arc<Mutex<bool>>,
    /// Counts effective changes; only changed while `expanded` is locked.
    generation: Arc<AtomicU64>,
    expanded_changed: MessageHub,
    expansion_changes: ValueStream<bool>,
    disposed: Arc<AtomicBool>,
    /// `is_expanded` (R15.1).
    natives: Natives,
}

impl Default for ExpansionCore {
    fn default() -> Self {
        Self::with_initial(false)
    }
}

#[derive(Default)]
struct ExpansionCommands {
    expand: Option<RelayCommand>,
    collapse: Option<RelayCommand>,
    toggle_expansion: Option<RelayCommand>,
}

impl ExpansionCore {
    fn with_initial(expanded: bool) -> Self {
        Self {
            expanded: Arc::new(Mutex::new(expanded)),
            generation: Arc::new(AtomicU64::new(0)),
            expanded_changed: MessageHub::new(),
            expansion_changes: ValueStream::hot(expanded),
            disposed: Arc::new(AtomicBool::new(false)),
            natives: Natives::default(),
        }
    }

    fn is_expanded(&self) -> bool {
        *lock(&self.expanded)
    }

    fn toggle_expansion(&self) {
        self.set_expanded(!self.is_expanded());
    }

    fn set_expanded(&self, expanded: bool) {
        if self.disposed.load(Ordering::Acquire) {
            return;
        }
        let changed = {
            let mut current = lock(&self.expanded);
            if *current == expanded {
                None
            } else {
                *current = expanded;
                Some(self.generation.fetch_add(1, Ordering::AcqRel) + 1)
            }
        };
        if let Some(generation) = changed {
            // R15.2: `is_expanded` commits before either send delivers.
            self.natives.publish(&[IS_EXPANDED], || {
                // The typed stream goes first, as in `DiscriminatorVm`. A
                // newer change that committed in the gap publishes its own
                // value, so this one is skipped and the stream ends on the
                // current value.
                let current = Arc::clone(&self.generation);
                self.expansion_changes.send_if(expanded, move || {
                    current.load(Ordering::Acquire) == generation
                });
                self.expanded_changed.send(Message::Custom {
                    sender_id: 0,
                    sender_name: "ExpandableState".into(),
                    name: expanded.to_string(),
                });
            });
        }
    }
}

impl ExpandableState {
    /// Creates collapsed expansion state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates expansion state with the requested initial value.
    pub fn with_initial(initially_expanded: bool) -> Self {
        Self {
            core: ExpansionCore::with_initial(initially_expanded),
            commands: Arc::default(),
        }
    }

    /// Creates expanded expansion state.
    pub fn new_expanded() -> Self {
        Self::with_initial(true)
    }

    /// Reports whether the state is expanded.
    pub fn is_expanded(&self) -> bool {
        self.core.natives.track(IS_EXPANDED);
        self.core.is_expanded()
    }

    /// Reports whether expansion would change the state.
    pub fn can_expand(&self) -> bool {
        !self.is_expanded()
    }

    /// Reports whether collapse would change the state.
    pub fn can_collapse(&self) -> bool {
        self.is_expanded()
    }

    /// Reports whether the state may be toggled. Always `true`.
    pub fn can_toggle_expansion(&self) -> bool {
        true
    }

    /// Expands the state and publishes one effective change.
    pub fn expand(&self) {
        self.set_expanded(true);
    }

    /// Collapses the state and publishes one effective change.
    pub fn collapse(&self) {
        self.set_expanded(false);
    }

    /// Sets the state from a `bool`: `true` behaves as [`ExpandableState::expand`]
    /// and `false` as [`ExpandableState::collapse`]. A call with the current
    /// value publishes nothing, and a call after [`ExpandableState::dispose`]
    /// does nothing.
    ///
    /// ```
    /// use vmx::ExpandableState;
    ///
    /// let state = ExpandableState::new();
    /// state.set_expanded(true);
    /// assert!(state.is_expanded());
    ///
    /// state.set_expanded(false);
    /// assert!(!state.is_expanded());
    /// ```
    pub fn set_expanded(&self, expanded: bool) {
        // R5.7, R16.7: an expansion change inside an evaluation frame is
        // refused and changes nothing.
        mutation_or("ExpandableState::set_expanded", (), || {
            self.core.set_expanded(expanded);
        });
    }

    /// Toggles the expansion state.
    pub fn toggle_expansion(&self) {
        mutation_or("ExpandableState::toggle_expansion", (), || {
            self.core.toggle_expansion();
        });
    }

    /// Returns the hub that publishes effective expansion changes.
    ///
    /// Its messages carry the new value only as the `"true"` or `"false"`
    /// message name; use [`expansion_changes`](Self::expansion_changes) to
    /// receive the new value as a `bool`. The expansion commands use this hub
    /// as their trigger.
    pub fn expanded_changed(&self) -> MessageStream {
        self.core.expanded_changed.clone().into()
    }

    /// Returns a typed stream of the new expansion value, one value per
    /// effective change (spec/05 §8 `IsExpandedChanged`).
    ///
    /// It does not replay the current value to a new subscriber. A verb call
    /// that does not change the state sends nothing. [`dispose`](Self::dispose)
    /// completes the stream. When a newer change commits before an older one
    /// publishes, the older value is skipped, so the stream ends on the
    /// current value.
    ///
    /// The returned handle shares the state's stream and is subscribe-only
    /// (ADR-0399): only this state sends, so that every value matches
    /// [`is_expanded`](Self::is_expanded).
    pub fn expansion_changes(&self) -> ReadOnlyValueStream<bool> {
        self.core.expansion_changes.clone().into()
    }

    /// Returns the command that runs [`ExpandableState::expand`] when
    /// [`ExpandableState::can_expand`] is true.
    ///
    /// Every call returns a clone of the same command. Its eligibility changes
    /// on each effective expansion change. This state owns the command:
    /// [`ExpandableState::dispose`] disposes it, and callers must not.
    pub fn expand_command(&self) -> RelayCommand {
        self.command(
            |commands| &mut commands.expand,
            |core| !core.is_expanded(),
            |core| core.set_expanded(true),
        )
    }

    /// Returns the command that runs [`ExpandableState::collapse`] when
    /// [`ExpandableState::can_collapse`] is true.
    ///
    /// Every call returns a clone of the same command. Its eligibility changes
    /// on each effective expansion change. This state owns the command:
    /// [`ExpandableState::dispose`] disposes it, and callers must not.
    pub fn collapse_command(&self) -> RelayCommand {
        self.command(
            |commands| &mut commands.collapse,
            ExpansionCore::is_expanded,
            |core| core.set_expanded(false),
        )
    }

    /// Returns the command that runs [`ExpandableState::toggle_expansion`]
    /// when [`ExpandableState::can_toggle_expansion`] is true.
    ///
    /// Every call returns a clone of the same command. Its eligibility changes
    /// on each effective expansion change. This state owns the command:
    /// [`ExpandableState::dispose`] disposes it, and callers must not.
    pub fn toggle_expansion_command(&self) -> RelayCommand {
        self.command(
            |commands| &mut commands.toggle_expansion,
            |_| true,
            ExpansionCore::toggle_expansion,
        )
    }

    /// Disposes the commands that were read, the owned change hub and the
    /// typed change stream, and makes later mutations inert.
    ///
    /// Every step runs, and the first panic resumes after the last step.
    /// Disposal is idempotent.
    pub fn dispose(&self) {
        mutation_or("ExpandableState::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        if self.core.disposed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.core.natives.release();
        // The commands stay cached, so a later read returns the same inert
        // command.
        let commands = {
            let commands = lock(&self.commands);
            [
                commands.expand.clone(),
                commands.collapse.clone(),
                commands.toggle_expansion.clone(),
            ]
        };
        let mut first_failure = None;
        for command in commands.into_iter().flatten() {
            retain_first_failure(&mut first_failure, || {
                command.dispose();
                Ok(())
            });
        }
        retain_first_failure(&mut first_failure, || {
            self.core.expanded_changed.dispose();
            Ok(())
        });
        retain_first_failure(&mut first_failure, || {
            self.core.expansion_changes.dispose();
            Ok(())
        });
        // Every step returns `Ok`, so only a captured panic can resume here.
        let _ = finish_with_first_failure(first_failure);
    }

    // Builds the command in `slot` on its first read. The cache lock orders the
    // build against `dispose`: a command built after disposal claimed the flag
    // is disposed at once, and one built before is in the cache when
    // `dispose` reads it.
    fn command(
        &self,
        slot: fn(&mut ExpansionCommands) -> &mut Option<RelayCommand>,
        predicate: fn(&ExpansionCore) -> bool,
        task: fn(&ExpansionCore),
    ) -> RelayCommand {
        let mut commands = lock(&self.commands);
        let slot = slot(&mut commands);
        if let Some(command) = slot {
            return command.clone();
        }
        let disposed = self.core.disposed.load(Ordering::Acquire);
        let predicate_core = self.core.clone();
        let task_core = self.core.clone();
        // A library command: its predicate runs untracked (R10.10).
        let mut builder = RelayCommand::builder()
            .shared_action(move || task(&task_core))
            .can_execute(move || predicate(&predicate_core))
            .untracked_predicate();
        if !disposed {
            builder = builder.trigger(self.core.expanded_changed.clone());
        }
        let command = builder.build();
        if disposed {
            // The getter may run inside an evaluation frame (R5.7).
            command.dispose_now();
        }
        *slot = Some(command.clone());
        command
    }
}

impl ReadSource for ExpandableState {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.core
            .natives
            .track_read("ExpandableState", &[IS_EXPANDED], name)
    }
}

impl Expandable for ExpandableState {
    fn can_expand(&self) -> bool {
        ExpandableState::can_expand(self)
    }

    fn is_expanded(&self) -> bool {
        ExpandableState::is_expanded(self)
    }

    fn expand(&self) {
        ExpandableState::expand(self);
    }
}

impl Collapsible for ExpandableState {
    fn can_collapse(&self) -> bool {
        ExpandableState::can_collapse(self)
    }

    fn collapse(&self) {
        ExpandableState::collapse(self);
    }
}

impl ExpansionTogglable for ExpandableState {
    fn can_toggle_expansion(&self) -> bool {
        ExpandableState::can_toggle_expansion(self)
    }

    fn toggle_expansion(&self) {
        ExpandableState::toggle_expansion(self);
    }
}

impl<T: VmNode> Constructable for T {
    fn can_construct(&self) -> bool {
        !self.lifecycle_publication_pending()
            && matches!(
                self.status(),
                ConstructionStatus::Destructed | ConstructionStatus::Constructed
            )
    }

    fn construct(&self) {
        let _ = VmNode::construct(self);
    }
}

impl<T: VmNode> Destructable for T {
    fn can_destruct(&self) -> bool {
        !self.lifecycle_publication_pending()
            && matches!(
                self.status(),
                ConstructionStatus::Constructed | ConstructionStatus::Destructed
            )
    }

    fn destruct(&self) {
        let _ = VmNode::destruct(self);
    }
}

impl<T: VmNode> Reconstructable for T {
    fn can_reconstruct(&self) -> bool {
        !self.lifecycle_publication_pending() && self.status() == ConstructionStatus::Constructed
    }

    fn reconstruct(&self) {
        // Mirror the lifecycle rule (spec/02, spec/14 §2.3): reconstruct only
        // from Constructed. From any other status it does nothing.
        if !self.can_reconstruct() {
            return;
        }
        if VmNode::destruct(self).is_err() {
            return;
        }
        // A background destruct settles later; construct again once it
        // reaches Destructed, as the inherent `reconstruct` does (#748).
        let node = self.clone();
        let construct_when_destructed = move || {
            if node.status() == ConstructionStatus::Destructed {
                let _ = VmNode::construct(&node);
            }
        };
        let deferred = self.status() != ConstructionStatus::Destructed
            && self.when_lifecycle_settled(Box::new(construct_when_destructed.clone()));
        if !deferred {
            // The destruct settled at once, or meanwhile.
            construct_when_destructed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, ExpandableState};

    #[test]
    fn expansion_commands_do_not_hold_the_command_cache() {
        let state = ExpandableState::new();
        let _commands = [
            state.expand_command(),
            state.collapse_command(),
            state.toggle_expansion_command(),
        ];

        // The command closures share only the core, so the cache has no
        // second owner and the state and its commands drop without a cycle.
        assert_eq!(Arc::strong_count(&state.commands), 1);
    }
}
