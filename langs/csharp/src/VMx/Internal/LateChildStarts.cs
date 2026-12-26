using VMx.Components;
using VMx.Lifecycle;

namespace VMx.Internal;

/// <summary>
/// Start records of the children that an auto-construct-on-add attaches
/// while the container is Constructing (spec/06 §5.1). The add attaches the
/// child under the membership gate and starts it only after it releases the
/// gate, so the construct walk can pull the child first. The add registers a
/// record in the current walk's scope as it attaches the child, and marks it
/// done after it ends its membership transaction. The walk never starts a late
/// child: it waits for that attempt, then joins the child. Each walk owns its
/// scope, so a stale walk (abandoned, failed, or no longer current) never
/// takes or clears another walk's records, and a scope's records go with it.
/// </summary>
internal sealed class LateChildStarts
{
    private readonly object _gate = new();
    private Walk? _current;

    /// <summary>
    /// Test-only seam: runs at each <see cref="LateChildStage"/>. Production
    /// code never sets it.
    /// </summary>
    internal Action<IComponentVM, LateChildStage>? ProbeForTesting { get; set; }

    /// <summary>One add's start attempt of its child.</summary>
    internal sealed class Record
    {
        private readonly TaskCompletionSource<bool> _attempted =
            new(TaskCreationOptions.RunContinuationsAsynchronously);

        /// <summary>The walk scope the record was registered in, if any.</summary>
        internal Walk? Scope { get; init; }

        /// <summary>
        /// Completes once the add ended its membership transaction after its
        /// construct attempt, on success or after its rollback (ADR-0218 rule 4).
        /// </summary>
        internal Task Attempted => _attempted.Task;

        internal void MarkDone() => _attempted.TrySetResult(true);
    }

    /// <summary>One construct walk's scope of start records.</summary>
    internal sealed class Walk
    {
        private readonly LateChildStarts _owner;
        private readonly IComponentVM _container;
        private readonly Dictionary<IComponentVM, Record> _records =
            new(ComponentVMBase.ChildReferenceComparer.Instance);
        // The records this walk took; only the sequential walk reads it.
        private readonly Dictionary<IComponentVM, Record> _taken =
            new(ComponentVMBase.ChildReferenceComparer.Instance);
        private bool _ended;

        internal Walk(LateChildStarts owner, IComponentVM container)
        {
            _owner = owner;
            _container = container;
        }

        /// <summary>Under the owner's lock: registers or drops a child's record.</summary>
        internal void SetLocked(IComponentVM child, Record? record)
        {
            if (_ended) return;
            if (record is null) _records.Remove(child);
            else _records[child] = record;
        }

        /// <summary>Under the owner's lock: removes a record if it is still the child's.</summary>
        internal void RemoveLocked(IComponentVM child, Record record)
        {
            if (_records.TryGetValue(child, out var registered) && ReferenceEquals(registered, record))
                _records.Remove(child);
        }

        /// <summary>Takes the record of a late child this walk visits.</summary>
        internal bool Take(IComponentVM child)
        {
            Record? record;
            lock (_owner._gate)
            {
                if (!_records.TryGetValue(child, out record)) return false;
                _records.Remove(child);
            }
            _taken[child] = record;
            return true;
        }

        /// <summary>Ends this walk's scope; another walk's scope is never touched.</summary>
        internal void End()
        {
            lock (_owner._gate)
            {
                if (_ended) return;
                _ended = true;
                _records.Clear();
                if (ReferenceEquals(_owner._current, this)) _owner._current = null;
            }
            _owner.Probe(_container, LateChildStage.WalkEnded);
        }

        /// <summary>Test-only probe: the commit step is about to take the membership gate.</summary>
        internal void ProbeSealing() => _owner.Probe(_container, LateChildStage.Sealing);

        /// <summary>
        /// The walk's join of a joined child: a late child is joined after its
        /// add's start attempt, unless it is no longer a member then
        /// (ADR-0186); a population child is joined at once.
        /// </summary>
        internal Task Join(IComponentVM child, Func<IComponentVM, bool> isMember)
            => _taken.TryGetValue(child, out var record)
                ? JoinAfterAttemptAsync(child, record, isMember)
                : child.JoinConstructAsync();

        private Task JoinAfterAttemptAsync(IComponentVM child, Record record, Func<IComponentVM, bool> isMember)
        {
            if (record.Attempted.IsCompleted)
                return isMember(child) ? child.JoinConstructAsync() : Task.CompletedTask;
            _owner.Probe(child, LateChildStage.WalkWaitingOnAdd);
            return JoinAfterPendingAttemptAsync(child, record, isMember);
        }

        private static async Task<ConstructionStatus> JoinAfterPendingAttemptAsync(
            IComponentVM child, Record record, Func<IComponentVM, bool> isMember)
        {
            await record.Attempted.ConfigureAwait(false);
            if (!isMember(child)) return child.Status;
            var construct = child.JoinConstructAsync();
            await construct.ConfigureAwait(false);
            return ComponentVMBase.SettledStatus(child, construct);
        }
    }

    /// <summary>
    /// Starts a construct walk's scope; call it before the walk's initial
    /// snapshot. An older walk's scope stops being current.
    /// </summary>
    internal Walk BeginWalk(IComponentVM container)
    {
        var walk = new Walk(this, container);
        lock (_gate) _current = walk;
        return walk;
    }

    /// <summary>
    /// Called under the membership gate as an add attaches
    /// <paramref name="child"/>. When the add will start the child
    /// (auto-construct-on-add while Constructing), returns its record and
    /// registers it in the current walk's scope, if any; otherwise drops any
    /// earlier record of that child from that scope.
    /// </summary>
    internal Record? AttachLocked(IComponentVM child, bool willStart)
    {
        lock (_gate)
        {
            var scope = _current;
            var record = willStart ? new Record { Scope = scope } : null;
            scope?.SetLocked(child, record);
            return record;
        }
    }

    /// <summary>
    /// Removes <paramref name="record"/> from its scope if it is still
    /// <paramref name="child"/>'s. A failed add calls it as it undoes its
    /// attach, so the walk then finds the child gone (ADR-0186).
    /// </summary>
    internal void Remove(IComponentVM child, Record? record)
    {
        if (record?.Scope is not { } scope) return;
        lock (_gate) scope.RemoveLocked(child, record);
    }

    /// <summary>
    /// Marks the add's start attempt done. The add calls it after it ended its
    /// membership transaction, on success or after its rollback, so a walk
    /// that waits on the attempt resumes outside that transaction (ADR-0218
    /// rule 4).
    /// </summary>
    internal static void Finish(Record? record) => record?.MarkDone();

    internal void Probe(IComponentVM child, LateChildStage stage)
        => ProbeForTesting?.Invoke(child, stage);
}
