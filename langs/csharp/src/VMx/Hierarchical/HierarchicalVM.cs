using System.Collections.ObjectModel;
using VMx.Components;
using VMx.Internal;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Hierarchical;

/// <summary>
/// Abstract recursive tree ViewModel. Each node carries a typed
/// <typeparamref name="TModel"/> and may contain children of the same concrete
/// type <typeparamref name="TVM"/>.
///
/// Children are <b>lazy by default</b>: the children factory is not invoked
/// until <see cref="Children"/> is first accessed. Eager materialization can be
/// requested by passing <see langword="true"/> for the <c>eagerChildren</c>
/// constructor parameter — this node then materializes its children and
/// constructs each of them during <see cref="ComponentVMBase.OnConstruct"/>,
/// in depth-first order. The option applies per node (spec/18 §4): the whole
/// subtree is eager when the children factory creates eager nodes.
///
/// See spec/18-hierarchical-vm.md and ADR-0028.
/// </summary>
/// <typeparam name="TModel">Domain model carried by this node.</typeparam>
/// <typeparam name="TVM">Concrete subclass type (recursive constraint per ADR-0028 §3.2).</typeparam>
public abstract class HierarchicalVM<TModel, TVM> : ComponentVMBase, IEnumerable<IComponentVM>
    where TVM : HierarchicalVM<TModel, TVM>
{
    private readonly Func<TVM, IEnumerable<TVM>> _childrenFactory;
    private readonly bool _eagerChildren;

    private TVM? _hierarchicalParent;
    // The root of this node's tree. A root holds itself; a child takes its parent's
    // root when it attaches, and a moved subtree is restamped (ADR-0247 §2.1).
    private TVM _treeRoot;
    private List<TVM>? _children;
    private ReadOnlyCollection<TVM>? _pathCache;
    private readonly List<TVM> _parkedAttachItems = [];
    private bool _materializingChildren;
    private bool _materializationReentered;

    private sealed class BatchCandidate<TKey> where TKey : notnull
    {
        public BatchCandidate(
            TVM item,
            TKey key,
            BatchParentKey<TKey> parentKey,
            bool retainIfMissing,
            IReadOnlyList<KeyValuePair<TKey, TVM>> subtree)
        {
            Item = item;
            Key = key;
            ParentKey = parentKey;
            RetainIfMissing = retainIfMissing;
            Subtree = subtree;
        }

        public TVM Item { get; }
        public TKey Key { get; }
        public BatchParentKey<TKey> ParentKey { get; }
        public bool RetainIfMissing { get; }

        // Keys and nodes of the candidate's materialized descendants, in
        // pre-order (spec/18 §6, ADR-0212). They join the index on attach.
        public IReadOnlyList<KeyValuePair<TKey, TVM>> Subtree { get; }
    }

    // ── Constructor ─────────────────────────────────────────────────────────

    /// <summary>
    /// Initializes a new node.
    /// </summary>
    /// <param name="model">Domain model for this node.</param>
    /// <param name="childrenFactory">
    /// Factory invoked with this node to produce child instances. Called lazily on
    /// first access to <see cref="Children"/> unless <c>eagerChildren</c> is
    /// <see langword="true"/>.
    /// </param>
    /// <param name="hub">Message hub for pub/sub.</param>
    /// <param name="dispatcher">Dispatcher for async/background work.</param>
    /// <param name="name">Optional VM name (defaults to type name).</param>
    /// <param name="hint">Optional display hint string.</param>
    /// <param name="eagerChildren">
    /// When <see langword="true"/>, this node materializes and constructs its
    /// children at construct time (depth-first). The option applies to this
    /// node's children only. It continues deeper only through children that
    /// are eager themselves. Default is <see langword="false"/> (lazy).
    /// </param>
    protected HierarchicalVM(
        TModel model,
        Func<TVM, IEnumerable<TVM>> childrenFactory,
        IMessageHub hub,
        IDispatcher dispatcher,
        string? name = null,
        string hint = "",
        bool eagerChildren = false)
        : base(
            name ?? typeof(TVM).Name,
            hint,
            hub,
            dispatcher,
            onConstruct: null,
            onDestruct: null)
    {
        Model = model;
        _childrenFactory = childrenFactory;
        _eagerChildren = eagerChildren;
        _treeRoot = (TVM)this;
    }

    // ── Model ────────────────────────────────────────────────────────────────

    /// <summary>The domain model carried by this tree node.</summary>
    public TModel Model { get; }

    // ── Tree identity predicates ─────────────────────────────────────────────
    // The tree getters are native nodes of registered reactive state (R15.1).
    // Each node has three: HierarchicalParent, Children and Path. The other
    // getters read through them: IsRoot, IsFirst and IsLast read this node's
    // HierarchicalParent (and the parent's Children), IsLeaf and enumeration
    // read Children, and Depth reads Path. Path is cached and spans the
    // ancestors, so each structural operation commits the nodes of every
    // instance that it changes (R15.2): HierarchicalParent of each node whose
    // parent changes, Children of each node whose list changes, and Path of
    // each materialized node whose path changes.

    /// <summary>The parent node; <see langword="null"/> when this node is the root.</summary>
    public TVM? HierarchicalParent
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(HierarchicalParent));
            return _hierarchicalParent;
        }
    }

    /// <summary><see langword="true"/> when <see cref="HierarchicalParent"/> is <see langword="null"/>.</summary>
    public bool IsRoot
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(HierarchicalParent));
            return _hierarchicalParent is null;
        }
    }

    /// <summary>
    /// Distance from the root. Root is 0; a child of root is 1; etc.
    /// Derived from the cached <see cref="Path"/> (root-to-this, inclusive), so it
    /// rides the same cache and invalidation rather than recursing per call.
    /// </summary>
    public int Depth => Path.Count - 1;

    /// <summary>
    /// <see langword="true"/> when this node has no children.
    /// Note: accessing this property materializes <see cref="Children"/> if not yet done.
    /// </summary>
    public bool IsLeaf => Children.Count == 0;

    /// <summary>
    /// <see langword="true"/> when this is the first child in its parent's
    /// <see cref="Children"/> list. Always <see langword="false"/> for the root.
    /// </summary>
    public bool IsFirst
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(HierarchicalParent));
            return _hierarchicalParent is not null &&
                _hierarchicalParent.Children.Count > 0 &&
                ReferenceEquals(_hierarchicalParent.Children[0], this);
        }
    }

    /// <summary>
    /// <see langword="true"/> when this is the last child in its parent's
    /// <see cref="Children"/> list. Always <see langword="false"/> for the root.
    /// </summary>
    public bool IsLast
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(HierarchicalParent));
            return _hierarchicalParent is not null &&
                _hierarchicalParent.Children.Count > 0 &&
                ReferenceEquals(_hierarchicalParent.Children[_hierarchicalParent.Children.Count - 1], this);
        }
    }

    // ── Children ─────────────────────────────────────────────────────────────

    /// <summary>
    /// The ordered list of child nodes. Lazily materialized on first access
    /// unless <c>eagerChildren</c> was set at construction time.
    /// </summary>
    public IReadOnlyList<TVM> Children
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Children));
            return _children ?? MaterializeAndActivate();
        }
    }

    /// <summary>
    /// <see langword="true"/> when this node holds a child cache, which a first
    /// <see cref="Children"/> read, an eager construct or a structural call installs and
    /// <see cref="InvalidateChildren"/> drops (spec/18 §4.1, ADR-0337). Reading it calls no
    /// children factory, constructs no node and publishes no message.
    /// </summary>
    public bool IsChildrenMaterialized => _children is not null;

    /// <summary>
    /// The node followed by its materialized descendants in pre-order: each child's subtree
    /// comes after the node and before the next sibling (spec/18 §4.1, ADR-0337). The result is
    /// a new list snapshot on each call, so a later structural change does not alter it. The
    /// read calls no children factory, constructs no node and publishes no message, and a
    /// disposed node answers it, with its disposed descendants included.
    /// </summary>
    public IReadOnlyList<TVM> MaterializedSubtree()
    {
        var subtree = new List<TVM>();
        var stack = new Stack<TVM>();
        stack.Push((TVM)this);
        while (stack.Count > 0)
        {
            var node = stack.Pop();
            subtree.Add(node);
            if (node._children is null) continue;
            for (var index = node._children.Count - 1; index >= 0; index--)
                stack.Push(node._children[index]);
        }
        return subtree;
    }

    // ── Path ─────────────────────────────────────────────────────────────────

    /// <summary>
    /// Materialized, cached path from the root to this node (inclusive).
    /// The cache is invalidated when <see cref="HierarchicalParent"/> changes.
    /// </summary>
    public IReadOnlyList<TVM> Path
    {
        get
        {
            // Also on a cache hit, the path is a dependency (R5.2).
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Path));
            if (_pathCache is null)
                _pathCache = BuildPath();
            return _pathCache;
        }
    }

    // ── IEnumerable<IComponentVM> — supports Walk / WalkExpanded ─────────────

    /// <summary>
    /// Iterates the materialized <see cref="Children"/> as <see cref="IComponentVM"/> —
    /// enables <c>Tree.Walk</c> / <c>Tree.WalkExpanded</c> traversal.
    /// </summary>
    public IEnumerator<IComponentVM> GetEnumerator()
    {
        foreach (var child in Children)
            yield return child;
    }

    System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() =>
        GetEnumerator();

    // ── Lifecycle override — eager construction ───────────────────────────────

    /// <inheritdoc/>
    protected override void OnConstruct()
    {
        base.OnConstruct();

        if (_eagerChildren)
        {
            CompleteLifecycleHookAfter(TransitionChildrenAsync(
                Children.Cast<IComponentVM>().ToArray(),
                construct: true));
        }
    }

    // ── Structural mutation (add / remove / reparent) ─────────────────────────
    // Each structural call is one library mutation while native tracking is
    // on (R5.7, R15.2): refused inside an evaluation frame, run untracked, and
    // settled once when it returns.

    /// <summary>
    /// Adds <paramref name="child"/> to this node's <see cref="Children"/> list,
    /// sets its <see cref="HierarchicalParent"/>, and publishes
    /// <see cref="TreeStructureChangedMessage"/> on the hub.
    /// </summary>
    /// <exception cref="ObjectDisposedException">
    /// This node or the child's current parent is disposed (spec/18 §7.1).
    /// </exception>
    public void AddChild(TVM child)
        => ReactiveGraph.LibraryOperation("AddChild()", LibraryOperationKind.Mutation, (Self: this, Child: child),
            static s => s.Self.AttachChecked(s.Child, explicitReparent: false));

    /// <summary>
    /// Removes <paramref name="child"/> from this node's <see cref="Children"/> list
    /// and publishes <see cref="TreeStructureChangedMessage"/> on the hub.
    /// </summary>
    /// <exception cref="ObjectDisposedException">This node is disposed (spec/18 §7.1).</exception>
    public void RemoveChild(TVM child)
        => ReactiveGraph.LibraryOperation("RemoveChild()", LibraryOperationKind.Mutation, (Self: this, Child: child),
            static s => s.Self.DetachChild(s.Child));

    private void DetachChild(TVM child)
    {
        RejectStructuralReentry();
        ThrowHelper.ThrowIfNull(child, nameof(child));
        ThrowIfDisposed();

        EnsureChildrenMaterialized();
        // Match by identity (not Equals) so a TVM overriding Equals cannot
        // cause the wrong sibling to be removed — consistent with the HIER-018
        // cycle check and the reparent detach.
        var index = _children!.FindIndex(c => ReferenceEquals(c, child));
        if (index < 0) return;

        _children.RemoveAt(index);
        child.SetHierarchicalParent(null);
        // R15.2: every changed node commits before the first send.
        if (ReactiveGraph.NativeTracking) CommitNative(nameof(Children));

        // The structure message goes first; the child's Parent message follows, so a
        // change made by a Parent subscriber is published after it (ADR-0284).
        SendFromNode(new TreeStructureChangedMessage(
            Source: this,
            Change: TreeStructureChange.Removed,
            Affected: child,
            Index: index));
        child.NotifyHierarchicalParentChanged();
    }

    /// <summary>
    /// Moves <paramref name="child"/> from its current parent to this node,
    /// updating parent references and publishing a
    /// <see cref="TreeStructureChange.Reparented"/> message on the hub.
    /// </summary>
    /// <exception cref="ObjectDisposedException">
    /// This node or the child's current parent is disposed (spec/18 §7.1).
    /// </exception>
    public void ReparentChild(TVM child)
        => ReactiveGraph.LibraryOperation("ReparentChild()", LibraryOperationKind.Mutation, (Self: this, Child: child),
            static s => s.Self.AttachChecked(s.Child, explicitReparent: true));

    /// <summary>The checks and the link of <see cref="AddChild"/> and <see cref="ReparentChild"/>.</summary>
    private void AttachChecked(TVM child, bool explicitReparent)
    {
        RejectStructuralReentry();
        ThrowHelper.ThrowIfNull(child, nameof(child));
        ThrowIfDisposed();
        AttachChild(child, explicitReparent);
    }

    private void AttachChild(TVM child, bool explicitReparent)
    {
        if (ReferenceEquals(child.HierarchicalParent, this)) return;
        // A disposed parent's child list is frozen, so a transfer out of it
        // refuses before any materialization or mutation (spec/18 §7.1).
        if (child._hierarchicalParent is { } current && current.IsDisposed())
            throw new ObjectDisposedException(current.Name,
                $"Cannot move '{child.Name}' out of a disposed parent.");
        if (IsSelfOrAncestor(child))
            throw new InvalidOperationException(
                $"Cannot reparent '{child.Name}' under '{Name}': it is this node or one of its ancestors (HIER-018).");

        // A container refuses a view-model that has an owner (ADR-0236 §2.1 rule 2).
        if (child.GetMemberOwner() is { } owner)
            throw new InvalidOperationException($"Cannot attach '{child.Name}': it is a member of '{owner.Name}'.");

        // Materialize both collections before mutation so a factory failure
        // cannot leave the child detached from its original parent.
        EnsureChildrenMaterialized();
        var oldParent = child._hierarchicalParent;
        oldParent?.EnsureChildrenMaterialized();
        var oldIndex = oldParent?._children!.FindIndex(c => ReferenceEquals(c, child)) ?? -1;
        var newIndex = _children!.Count;

        if (oldIndex >= 0) oldParent!._children!.RemoveAt(oldIndex);
        try
        {
            _children.Add(child);
            child.SetHierarchicalParent((TVM)this);
        }
        catch
        {
            _children.RemoveAll(candidate => ReferenceEquals(candidate, child));
            if (oldIndex >= 0) oldParent!._children!.Insert(oldIndex, child);
            if (!ReferenceEquals(child._hierarchicalParent, oldParent))
                child.SetHierarchicalParent(oldParent);
            throw;
        }

        // A structural root that gains a parent hands its parked items to the new
        // structural root, so they stay reachable and counted (spec/18 §6, ADR-0281).
        // This runs after the link succeeds and before the notification.
        if (child._parkedAttachItems.Count > 0)
        {
            GetTreeRoot()._parkedAttachItems.AddRange(child._parkedAttachItems);
            child._parkedAttachItems.Clear();
        }

        // R15.2: every changed node commits before the first send: the
        // children of both parents. The link committed the child's nodes.
        if (ReactiveGraph.NativeTracking)
        {
            CommitNative(nameof(Children));
            if (oldIndex >= 0) oldParent!.CommitNative(nameof(Children));
        }

        var reparented = explicitReparent || oldParent is not null;
        // The structure message goes first; the child's Parent message follows, so a
        // change made by a Parent subscriber is published after it (ADR-0284).
        SendFromNode(new TreeStructureChangedMessage(
            Source: this,
            Change: reparented ? TreeStructureChange.Reparented : TreeStructureChange.Added,
            Affected: child,
            Index: reparented ? -1 : newIndex));
        child.NotifyHierarchicalParentChanged();
        // R4.2 (c): a child added, reparented or attached by a batch under an
        // activated node is activated.
        ActivateAttachedChild(child);
    }

    /// <summary>Number of missing-parent items retained on the structural root.</summary>
    public int ParkedAttachCount => GetTreeRoot()._parkedAttachItems.Count;

    /// <summary>
    /// Attaches an out-of-order, consumer-keyed batch beneath this node's
    /// structural root. Ordinary ingestion anomalies are returned as typed
    /// rejections; an existing same-key node is never replaced.
    /// </summary>
    /// <exception cref="ObjectDisposedException">
    /// This node or its structural root is disposed (spec/18 §7.1).
    /// </exception>
    public BatchAttachResult<TVM> AttachMany<TKey>(
        IEnumerable<TVM> items,
        Func<TVM, TKey> keyOf,
        Func<TVM, BatchParentKey<TKey>> parentKeyOf,
        MissingParentPolicy onMissingParent = MissingParentPolicy.Park)
        where TKey : notnull
    {
        return ReactiveGraph.LibraryOperation("AttachMany()", LibraryOperationKind.Mutation,
            (Self: this, Items: items, KeyOf: keyOf, ParentKeyOf: parentKeyOf, Policy: onMissingParent),
            static s => s.Self.AttachManyNow(s.Items, s.KeyOf, s.ParentKeyOf, s.Policy));
    }

    private BatchAttachResult<TVM> AttachManyNow<TKey>(
        IEnumerable<TVM> items,
        Func<TVM, TKey> keyOf,
        Func<TVM, BatchParentKey<TKey>> parentKeyOf,
        MissingParentPolicy onMissingParent)
        where TKey : notnull
    {
        RejectStructuralReentry();
        ThrowHelper.ThrowIfNull(items, nameof(items));
        ThrowHelper.ThrowIfNull(keyOf, nameof(keyOf));
        ThrowHelper.ThrowIfNull(parentKeyOf, nameof(parentKeyOf));
        ThrowIfDisposed();

        var root = GetTreeRoot();
        root.ThrowIfDisposed();
        var incoming = items.ToList();
        var parked = root._parkedAttachItems.ToList();
        root._parkedAttachItems.Clear();
        var batch = new BatchAttach<TKey>(root, keyOf, parentKeyOf, onMissingParent, incoming, parked);
        if (!batch.IndexExisting()) return batch.ToResult();
        batch.Classify();
        batch.ResolveParents();
        batch.ClassifyUnresolved();
        return batch.ToResult();
    }

    // The state of one AttachMany call. AttachMany runs the four phases in order, one
    // method each; the phases share these fields (spec/18 §6, ADR-0212, ADR-0281).
    private sealed class BatchAttach<TKey> where TKey : notnull
    {
        private readonly TVM _root;
        private readonly Func<TVM, TKey> _keyOf;
        private readonly Func<TVM, BatchParentKey<TKey>> _parentKeyOf;
        private readonly MissingParentPolicy _onMissingParent;
        private readonly List<TVM> _incoming;
        private readonly List<TVM> _parked;
        private readonly List<TVM> _added = new();
        private readonly List<TVM> _duplicates = new();
        private readonly List<TVM> _orphans = new();
        private readonly List<BatchAttachRejection<TVM>> _rejections = new();
        private readonly Dictionary<TKey, TVM> _existing = new();
        private readonly List<BatchCandidate<TKey>> _candidates = new();
        private readonly HashSet<TKey> _candidateKeys = new();
        // Each candidate's own key and item; its subtree claims stay in _candidateKeys only.
        private readonly Dictionary<TKey, TVM> _candidateItems = new();
        // The descendant claims of accepted candidates, by key (ADR-0212).
        private readonly Dictionary<TKey, TVM> _descendantClaims = new();
        private List<BatchCandidate<TKey>> _unresolved = new();

        public BatchAttach(
            TVM root,
            Func<TVM, TKey> keyOf,
            Func<TVM, BatchParentKey<TKey>> parentKeyOf,
            MissingParentPolicy onMissingParent,
            List<TVM> incoming,
            List<TVM> parked)
        {
            _root = root;
            _keyOf = keyOf;
            _parentKeyOf = parentKeyOf;
            _onMissingParent = onMissingParent;
            _incoming = incoming;
            _parked = parked;
        }

        // Phase 1: index the keys of the existing tree. Returns false when a selector
        // fails; the parked items go back to the root and every item is rejected.
        public bool IndexExisting()
        {
            try
            {
                foreach (var node in _root.MaterializedSubtree())
                {
                    var key = KeyOf(node);
                    if (!_existing.TryGetValue(key, out _)) _existing.Add(key, node);
                }
                return true;
            }
            catch (Exception exception)
            {
                _root._parkedAttachItems.AddRange(_parked);
                // A parked instance and a repeated incoming instance are each rejected once
                // (HIER-029, ADR-0281 rule 2).
                var seen = new HashSet<IComponentVM>(_parked, ChildReferenceComparer.Instance);
                var fresh = _incoming.Where(item => seen.Add(item)).ToList();
                _rejections.AddRange(_parked.Concat(fresh).Select(item => new BatchAttachRejection<TVM>(
                    item,
                    BatchAttachRejectionReason.SelectorFailed,
                    exception.Message)));
                return false;
            }
        }

        // Phase 2: classify each parked item, then each incoming item, and claim the keys
        // of an accepted candidate's materialized subtree (ADR-0212).
        public void Classify()
        {
            var seen = new HashSet<IComponentVM>(ChildReferenceComparer.Instance);
            foreach (var entry in _parked.Select(item => (Item: item, WasParked: true))
                         .Concat(_incoming.Select(item => (Item: item, WasParked: false))))
            {
                // A later copy of an instance this batch already classified gets no report;
                // the first copy keeps its outcome (HIER-029, ADR-0281).
                if (!seen.Add(entry.Item)) continue;
                TKey key;
                BatchParentKey<TKey> parentKey;
                try
                {
                    key = KeyOf(entry.Item);
                    parentKey = _parentKeyOf(entry.Item);
                }
                catch (Exception exception)
                {
                    if (entry.WasParked) _root._parkedAttachItems.Add(entry.Item);
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.SelectorFailed,
                        exception.Message));
                    continue;
                }

                if (_existing.ContainsKey(key))
                {
                    _duplicates.Add(entry.Item);
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.DuplicateExistingKey));
                    continue;
                }
                if (_descendantClaims.TryGetValue(key, out var claimHolder)
                    && ReferenceEquals(claimHolder, entry.Item))
                {
                    // The item is a descendant of an earlier candidate, so it is
                    // attached outside the indexed tree (spec/18 §6, ADR-0212).
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.AlreadyAttached));
                    continue;
                }
                // The same instance as the candidate that holds its key is reported once,
                // by that candidate (ADR-0281), so it is skipped here with no report.
                if (_candidateItems.TryGetValue(key, out var keyHolder) && ReferenceEquals(keyHolder, entry.Item))
                    continue;
                if (_candidateKeys.Contains(key))
                {
                    _duplicates.Add(entry.Item);
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.DuplicateBatchKey));
                    continue;
                }
                if (entry.Item._hierarchicalParent is not null)
                {
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.AlreadyAttached));
                    continue;
                }

                // The candidate also claims every key of its materialized subtree
                // (spec/18 §6, ADR-0212); the first claim of a key stays
                // authoritative.
                var subtree = new List<KeyValuePair<TKey, TVM>>();
                var claimed = new HashSet<TKey> { key };
                BatchAttachRejectionReason? subtreeRejection = null;
                string? subtreeDetail = null;
                foreach (var descendant in entry.Item.MaterializedSubtree().Skip(1))
                {
                    TKey descendantKey;
                    try
                    {
                        descendantKey = KeyOf(descendant);
                    }
                    catch (Exception exception)
                    {
                        subtreeRejection = BatchAttachRejectionReason.SelectorFailed;
                        subtreeDetail = exception.Message;
                        break;
                    }
                    if (_existing.ContainsKey(descendantKey))
                    {
                        subtreeRejection = BatchAttachRejectionReason.DuplicateExistingKey;
                        break;
                    }
                    if (_candidateKeys.Contains(descendantKey) || !claimed.Add(descendantKey))
                    {
                        subtreeRejection = BatchAttachRejectionReason.DuplicateBatchKey;
                        break;
                    }
                    subtree.Add(new KeyValuePair<TKey, TVM>(descendantKey, descendant));
                }
                if (subtreeRejection == BatchAttachRejectionReason.SelectorFailed)
                {
                    if (entry.WasParked) _root._parkedAttachItems.Add(entry.Item);
                    _rejections.Add(new BatchAttachRejection<TVM>(
                        entry.Item,
                        BatchAttachRejectionReason.SelectorFailed,
                        subtreeDetail));
                    continue;
                }
                if (subtreeRejection is { } duplicateReason)
                {
                    _duplicates.Add(entry.Item);
                    _rejections.Add(new BatchAttachRejection<TVM>(entry.Item, duplicateReason));
                    continue;
                }

                _candidateKeys.UnionWith(claimed);
                _candidateItems.Add(key, entry.Item);
                foreach (var claim in subtree)
                    _descendantClaims.Add(claim.Key, claim.Value);

                _candidates.Add(new BatchCandidate<TKey>(
                    entry.Item,
                    key,
                    parentKey,
                    entry.WasParked || _onMissingParent == MissingParentPolicy.Park,
                    subtree));
            }
        }

        // Phase 3: resolve parents in rounds, attaching each candidate whose parent is in the
        // tree, until no candidate makes progress. Then drop the parked copies of items this
        // batch attached (ADR-0281).
        public void ResolveParents()
        {
            _unresolved = _candidates;
            while (_unresolved.Count > 0)
            {
                var next = new List<BatchCandidate<TKey>>();
                var progressed = false;
                foreach (var candidate in _unresolved)
                {
                    TVM? parent;
                    if (candidate.ParentKey.IsRoot)
                        parent = _root;
                    else
                        _existing.TryGetValue(candidate.ParentKey.Key, out parent);
                    if (parent is null)
                    {
                        next.Add(candidate);
                        continue;
                    }

                    var parkedBefore = candidate.Item._parkedAttachItems.ToList();
                    try
                    {
                        parent.AddChild(candidate.Item);
                    }
                    catch (Exception exception)
                    {
                        RollbackBatchAttach(parent, candidate.Item);
                        // A link that succeeded moved the candidate's parked items to the root;
                        // the rolled-back attach returns them, in order (ADR-0281).
                        if (parkedBefore.Count > 0 && candidate.Item._parkedAttachItems.Count == 0)
                        {
                            _root._parkedAttachItems.RemoveAll(item => parkedBefore.Any(moved => ReferenceEquals(moved, item)));
                            candidate.Item._parkedAttachItems.AddRange(parkedBefore);
                        }
                        _rejections.Add(new BatchAttachRejection<TVM>(
                            candidate.Item,
                            BatchAttachRejectionReason.AttachmentFailed,
                            exception.Message));
                        continue;
                    }

                    _existing.Add(candidate.Key, candidate.Item);
                    foreach (var claim in candidate.Subtree)
                        _existing.Add(claim.Key, claim.Value);
                    _added.Add(candidate.Item);
                    progressed = true;
                }
                _unresolved = next;
                if (!progressed) break;
            }

            // An item this batch attached is in the tree now, so an earlier move of its parked
            // copy onto the root's list is stale and is dropped (ADR-0281).
            _root._parkedAttachItems.RemoveAll(item => _added.Any(attached => ReferenceEquals(attached, item)));
        }

        // Phase 4: classify each unresolved candidate as a cycle, an orphan or a missing parent.
        public void ClassifyUnresolved()
        {
            // A subtree key maps to the candidate that claims it, so a parent key
            // that names the candidate's own descendant is a cycle (ADR-0212).
            var unresolvedByKey = new Dictionary<TKey, BatchCandidate<TKey>>();
            foreach (var candidate in _unresolved)
            {
                unresolvedByKey.Add(candidate.Key, candidate);
                foreach (var claim in candidate.Subtree)
                    unresolvedByKey.Add(claim.Key, candidate);
            }
            foreach (var candidate in _unresolved)
            {
                var isCycle = BatchParentChainCycles(candidate, unresolvedByKey);
                var reason = isCycle
                    ? BatchAttachRejectionReason.Cycle
                    : BatchAttachRejectionReason.MissingParent;
                _rejections.Add(new BatchAttachRejection<TVM>(candidate.Item, reason));
                if (!isCycle)
                {
                    _orphans.Add(candidate.Item);
                    if (candidate.RetainIfMissing) _root._parkedAttachItems.Add(candidate.Item);
                }
            }
        }

        public BatchAttachResult<TVM> ToResult() =>
            new BatchAttachResult<TVM>(_added, _duplicates, _orphans, _rejections);

        // The one null-key check: a selector that returns null fails the item it is called for.
        private TKey KeyOf(TVM node)
        {
            var key = _keyOf(node);
            if (key is null) throw new InvalidOperationException("keyOf returned null.");
            return key;
        }
    }

    /// <summary>
    /// Drops this node's materialized child cache. The next <see cref="Children"/>
    /// access invokes the children factory again. Invalidating an unmaterialized
    /// node is a no-op.
    /// </summary>
    /// <exception cref="ObjectDisposedException">This node is disposed (spec/18 §7.1).</exception>
    public void InvalidateChildren() => ReactiveGraph.LibraryOperation("InvalidateChildren()",
        LibraryOperationKind.Mutation, this, static self =>
    {
        self.RejectStructuralReentry();
        self.ThrowIfDisposed();
        self.DropChildren();
    });

    private void DropChildren()
    {
        if (_children is null) return;
        var native = ReactiveGraph.NativeTracking;
        foreach (var child in _children)
        {
            if (!ReferenceEquals(child._hierarchicalParent, this)) continue;
            child._hierarchicalParent = null;
            // R15.2: the dropped child's parent, and through the restamp the paths of its subtree.
            if (native) child.CommitNative(nameof(HierarchicalParent));
            child.RestampSubtree(child);
        }
        _children = null;
        if (native) CommitNative(nameof(Children));
        SendFromNode(PropertyChangedMessage<IComponentVM>.Create(
            this, Name, nameof(Children)));
    }

    /// <summary>
    /// Drops cached children for this node and all materialized descendants.
    /// A disposed descendant keeps its cache, but its materialized children
    /// are still visited (spec/18 §7.1).
    /// </summary>
    /// <exception cref="ObjectDisposedException">This node is disposed (spec/18 §7.1).</exception>
    public void InvalidateSubtree() => ReactiveGraph.LibraryOperation("InvalidateSubtree()",
        LibraryOperationKind.Mutation, this, static self =>
    {
        self.RejectStructuralReentry();
        self.ThrowIfDisposed();
        self.DropSubtree();
    });

    private void DropSubtree()
    {
        // Post-order over the materialized subtree with an explicit stack, in place of
        // one call frame per level (ADR-0247 §2.3). A node drops its children after its
        // own children have dropped theirs, and a disposed node keeps its cache while its
        // materialized children are still visited (spec/18 §7.1).
        var open = new Stack<DropFrame>();
        EnterDrop((TVM)this, open);
        while (open.Count > 0)
        {
            var frame = open.Peek();
            if (frame.Next < frame.Children.Length)
            {
                EnterDrop(frame.Children[frame.Next++], open);
                continue;
            }
            open.Pop();
            if (!frame.Node.IsDisposed()) frame.Node.DropChildren();
        }
    }

    private static void EnterDrop(TVM node, Stack<DropFrame> open)
    {
        node.RejectStructuralReentry();
        if (node._children is null) return;
        open.Push(new DropFrame(node, node._children.ToArray()));
    }

    private sealed class DropFrame
    {
        public DropFrame(TVM node, TVM[] children)
        {
            Node = node;
            Children = children;
        }

        public TVM Node { get; }
        public TVM[] Children { get; }
        public int Next { get; set; }
    }

    /// <inheritdoc/>
    protected override void OnDispose()
    {
        _parkedAttachItems.Clear();
        base.OnDispose();
    }

    // ── Internal helpers ─────────────────────────────────────────────────────

    private List<TVM> MaterializeChildren()
    {
        if (_materializingChildren)
        {
            _materializationReentered = true;
            throw new InvalidOperationException(
                "The children factory re-entered structural materialization.");
        }
        _materializingChildren = true;
        _materializationReentered = false;
        try
        {
            var list = new List<TVM>(_childrenFactory((TVM)this));
            if (_materializationReentered)
                throw new InvalidOperationException(
                    "The children factory re-entered a structural operation.");

            var seen = new List<TVM>();
            foreach (var child in list)
            {
                if (child is null)
                    throw new InvalidOperationException("The children factory returned a null child.");
                if (seen.Any(existing => ReferenceEquals(existing, child)))
                    throw new InvalidOperationException("The children factory returned duplicate child identity.");
                seen.Add(child);
                if (IsSelfOrAncestor(child))
                    throw new InvalidOperationException(
                        "The children factory returned this node or one of its ancestors.");
                if (child._hierarchicalParent is not null)
                    throw new InvalidOperationException("The children factory returned an already-parented child.");
                if (child.GetMemberOwner() is { } owner)
                    throw new InvalidOperationException(
                        $"The children factory returned '{child.Name}', a member of '{owner.Name}'.");
            }
            // Initial hydration is silent, but it still changes ancestry.
            // Stamp each child's root and clear any path cached by the factory
            // before exposing the commit. The changed nodes of each child commit
            // (R15.2); inside an evaluation frame the commits are deferred.
            var native = ReactiveGraph.NativeTracking;
            foreach (var child in list)
            {
                child._hierarchicalParent = (TVM)this;
                if (native) child.CommitNative(nameof(HierarchicalParent));
                child.RestampSubtree(_treeRoot);
            }
            return list;
        }
        finally
        {
            _materializingChildren = false;
            _materializationReentered = false;
        }
    }

    private void RejectStructuralReentry()
    {
        if (!_materializingChildren) return;
        _materializationReentered = true;
        throw new InvalidOperationException(
            "The children factory re-entered a structural operation on its receiver.");
    }

    /// <summary>
    /// A disposed node's child list is frozen: every structural call on it
    /// refuses, also one that would do nothing (spec/18 §7.1, ADR-0190).
    /// </summary>
    private void ThrowIfDisposed()
    {
        if (IsDisposed())
            throw new ObjectDisposedException(Name,
                "A disposed tree node refuses structural calls.");
    }

    private TVM GetTreeRoot() => _treeRoot;

    // True when candidate is this node or one of its ancestors (HIER-018). The checks run
    // in the order of ADR-0248 §2.2 (R2). The stored tree roots decide every case except
    // a move within one tree, and only that case walks the receiver's ancestors.
    private bool IsSelfOrAncestor(TVM candidate)
    {
        // (a) The candidate is this node.
        if (ReferenceEquals(candidate, this)) return true;
        // (b) The candidate is in another tree, so no cycle is possible.
        if (!ReferenceEquals(candidate._treeRoot, _treeRoot)) return false;
        // (c) The same tree and no parent: the candidate is that tree's root, an ancestor.
        if (candidate._hierarchicalParent is null) return true;
        // (d) The same tree and a parent: a cycle only if the candidate is an ancestor.
        for (TVM? node = _hierarchicalParent; node is not null; node = node._hierarchicalParent)
            if (ReferenceEquals(node, candidate)) return true;
        return false;
    }

    private static bool BatchParentChainCycles<TKey>(
        BatchCandidate<TKey> candidate,
        IReadOnlyDictionary<TKey, BatchCandidate<TKey>> unresolved)
        where TKey : notnull
    {
        var seen = new HashSet<TKey>();
        BatchCandidate<TKey>? current = candidate;
        while (current is not null)
        {
            if (!seen.Add(current.Key)) return true;
            if (current.ParentKey.IsRoot) return false;
            unresolved.TryGetValue(current.ParentKey.Key, out current);
        }
        return false;
    }

    private static void RollbackBatchAttach(TVM parent, TVM child)
    {
        var native = ReactiveGraph.NativeTracking;
        if (parent._children is not null)
        {
            parent._children.RemoveAll(item => ReferenceEquals(item, child));
            if (native) parent.CommitNative(nameof(Children));
        }
        child._hierarchicalParent = null;
        // R15.2: the rolled-back link's nodes.
        if (native) child.CommitNative(nameof(HierarchicalParent));
        child.RestampSubtree(child);
    }

    private void EnsureChildrenMaterialized()
    {
        if (_children is null) MaterializeAndActivate();
    }

    // R5.7, R15.2: the factory runs untracked as one library mutation, also
    // when a frame's read materializes the children, which is not refused.
    // Inside an evaluation its commits wait until the outermost evaluation
    // returns.
    private List<TVM> MaterializeAndActivate()
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Mutation, this,
            static node => node.MaterializeAndActivateNow());

    private List<TVM> MaterializeAndActivateNow()
    {
        var children = MaterializeChildren();
        _children = children;
        // R4.2 (c): children that materialize under an activated node are
        // activated at once, after the cache is set, so a baseline that reads
        // Children does not materialize again. The baselines run user code, so
        // they walk a copy.
        if (IsReactiveActivated) ActivateAttached(children.ToArray());
        return children;
    }

    internal override ComponentVMBase? HierarchicalParentNode => _hierarchicalParent;

    /// <summary>
    /// The materialized children that the activation of this node cascades
    /// to (R4.1 step 2). An unmaterialized node does not materialize.
    /// </summary>
    private protected override IEnumerable<IComponentVM> ReactiveChildren()
        => _children?.ToArray() ?? [];

    /// <summary>
    /// The native nodes of this class (R15.1). A getter that reads more than
    /// one node, such as <see cref="IsFirst"/>, records the others itself.
    /// </summary>
    private protected override string? NativeNodeOf(string name)
        => name switch
        {
            nameof(HierarchicalParent) or nameof(IsRoot) or nameof(IsFirst) or nameof(IsLast) => nameof(HierarchicalParent),
            nameof(Children) or nameof(IsLeaf) => nameof(Children),
            nameof(Path) or nameof(Depth) => nameof(Path),
            _ => base.NativeNodeOf(name),
        };

    private ReadOnlyCollection<TVM> BuildPath()
    {
        var chain = new List<TVM>();
        TVM? node = (TVM)this;
        while (node is not null)
        {
            chain.Add(node);
            node = node._hierarchicalParent;
        }
        chain.Reverse();
        return chain.AsReadOnly();
    }

    // Links this node to parent and restamps its subtree. It publishes nothing: a
    // structural call sends the HierarchicalParent change after its
    // TreeStructureChangedMessage (ADR-0284).
    private void SetHierarchicalParent(TVM? parent)
    {
        if (ReferenceEquals(_hierarchicalParent, parent)) return;

        _hierarchicalParent = parent;
        // R15.2: the link's node; the restamp commits the subtree's paths.
        if (ReactiveGraph.NativeTracking) CommitNative(nameof(HierarchicalParent));
        // A child takes its parent's root; a node without a parent is its own root.
        // The path cache of this node and of every materialized descendant is cleared
        // in the same traversal (ADR-0247 §2.1).
        RestampSubtree(parent is null ? (TVM)this : parent._treeRoot);
    }

    // Publishes this node's Parent property change on its own hub. A structural call
    // sends it after the receiver's TreeStructureChangedMessage (spec/18 §7, ADR-0284).
    private void NotifyHierarchicalParentChanged() =>
        SendFromNode(PropertyChangedMessage<IComponentVM>.Create(
            this, Name, nameof(HierarchicalParent)));

    /// <summary>
    /// Sends <paramref name="message"/> from this node on its hub. While
    /// native tracking is on, it is a publication of this node (R9.8, R15.2):
    /// its queued announcements go first, and the send holds the drain. The
    /// structural call committed the changed nodes before. The flush can
    /// dispose this node, which then sends nothing more.
    /// </summary>
    private void SendFromNode<TMessage>(TMessage message) where TMessage : IMessage
    {
        if (!ReactiveGraph.NativeTracking)
        {
            Hub.Send(message);
            return;
        }
        PublishNative(null, (Node: this, Message: message), static s =>
        {
            if (!s.Node.IsDisposed()) s.Node.Hub.Send(s.Message);
        });
    }

    // Sets the tree root of this node and of every materialized descendant to root, and
    // clears their path caches. One explicit stack covers the subtree, so a deep chain
    // costs heap, not call stack (ADR-0247 §2.1, §2.3).
    private void RestampSubtree(TVM root)
    {
        // R15.2: the Path of this node and of each materialized descendant
        // changes, and with it Depth.
        var native = ReactiveGraph.NativeTracking;
        _treeRoot = root;
        _pathCache = null;
        if (native) CommitNative(nameof(Path));
        if (_children is null) return;

        var pending = new Stack<TVM>();
        pending.Push((TVM)this);
        while (pending.Count > 0)
        {
            var node = pending.Pop();
            if (node._children is null) continue;
            foreach (var child in node._children)
            {
                child._treeRoot = root;
                child._pathCache = null;
                if (native) child.CommitNative(nameof(Path));
                pending.Push(child);
            }
        }
    }
}
