using VMx.Components;
using VMx.State;

namespace VMx.Reactive;

/// <summary>
/// The keyed driver of a resource (R14.3 to R14.7): a constructed-kind reaction
/// of the resource's owner that starts, supersedes and cancels the loads by the
/// key and the enable condition that it evaluates in its frame.
/// </summary>
/// <remarks>
/// A consumer's <c>Reset()</c> changes nothing of the driver, as a consumer's
/// <c>Cancel()</c> does: the next key change or enable decides.
/// </remarks>
internal sealed class KeyedDriver<TKey, T> : Reaction
{
    private readonly AsyncResourceVM<T> _resource;
    private readonly IEqualityComparer<TKey> _comparer;
    private readonly bool _direct;

    // Dropped with the functions of the registration (R17.1).
    private FollowKeyOptions<TKey>? _options;

    // The key of the last evaluation that returned one (rule 6).
    private bool _hasKey;
    private TKey _currentKey = default!;

    // The key of the last load that entered Loading, whoever started it. Unset, it differs from every key (R14.3).
    private bool _hasStartedKey;
    private TKey _startedKey = default!;

    // The resource entered Loading, or it was not Idle at the installation (R14.3); R14.6 can clear it.
    private bool _startedBefore;

    // A disable cancelled the load in flight (rule 3). Every entry into Loading clears it.
    private bool _outdated;

    // The load in flight is the first one (R14.6).
    private bool _firstLoad;

    // The effective enable E (R14.3).
    private bool _effective;

    // A selector that failed is reported once until it succeeds again (rule 6).
    private bool _keyFailed;
    private bool _enabledFailed;

    internal KeyedDriver(ComponentVMBase host, AsyncResourceVM<T> resource, FollowKeyOptions<TKey> options)
        : base(host, "keyedDriver")
    {
        _resource = resource;
        _options = options;
        _comparer = options.Comparer ?? EqualityComparer<TKey>.Default;
        _direct = ReactiveEquality.RunsDirectly(_comparer);
        _startedBefore = StatusOf(resource) != AsyncResourceStatus.Idle;
        resource.LoadingEntered += OnLoadingEntered;
    }

    private static AsyncResourceStatus StatusOf(AsyncResourceVM<T> resource)
        => ReactiveGraph.Untracked(() => resource.State.Status);

    /// <summary>R14.3: a load of anyone entered Loading. A failing key keeps the previous started key.</summary>
    private void OnLoadingEntered()
    {
        _firstLoad = !_startedBefore;
        _startedBefore = true;
        _outdated = false;
        try
        {
            SetStartedKey(ReactiveGraph.Untracked(_options!.Key));
        }
        catch (Exception)
        {
            // The driver's own evaluation reports it (rule 6).
        }
    }

    /// <summary>
    /// The key of the load that starts, for the loader of a keyed resource
    /// (R14.1, R14.3). The loader runs after the load entered Loading, so this
    /// key replaces the one read then.
    /// </summary>
    internal TKey TakeLoadKey(Func<TKey> key)
    {
        var loaded = ReactiveGraph.Untracked(key);
        SetStartedKey(loaded);
        return loaded;
    }

    private void SetStartedKey(TKey key)
    {
        _hasStartedKey = true;
        _startedKey = key;
    }

    private protected override void Body(bool first)
    {
        var wasEffective = _effective;
        _effective = ReactiveGraph.RunFrame(this, evaluation: true, this, static driver => driver.Evaluate());
        if (_effective && !wasEffective) Enable();
        else if (!_effective && wasEffective) Disable();
        // Rule 2: the latest start wins. Rule 4: a key change while disabled is not remembered.
        else if (_effective && _startedBefore && KeyDiffers()) StartLoad(byKey: true);
    }

    /// <summary>
    /// Evaluates <c>Enabled</c> and <c>Key</c> in the driver's frame, and returns
    /// E: enabled, and a key was returned at least once (R14.3).
    /// </summary>
    private bool Evaluate()
    {
        var enabled = Succeeds(ref _enabledFailed, this, static driver => driver._options!.Enabled is not { } condition || condition());
        Succeeds(ref _keyFailed, this, static driver =>
        {
            driver._currentKey = driver._options!.Key();
            driver._hasKey = true;
            return true;
        });
        return enabled && _hasKey;
    }

    /// <summary>The result of <paramref name="selector"/>, or false when it throws, which is reported once until it succeeds (rule 6).</summary>
    private static bool Succeeds(ref bool failed, KeyedDriver<TKey, T> driver, Func<KeyedDriver<TKey, T>, bool> selector)
    {
        try
        {
            var result = selector(driver);
            failed = false;
            return result;
        }
        catch (Exception error)
        {
            if (!failed) ReactiveGraph.DiscardStreamFed(error);
            failed = true;
            return false;
        }
    }

    /// <summary>Rule 1, also at the driver's start.</summary>
    private void Enable()
    {
        if (!_startedBefore)
        {
            if (_options!.AutoLoad) StartLoad(byKey: false);
            return;
        }
        var retries = _options!.RetryOnEnable && StatusOf(_resource) == AsyncResourceStatus.Error;
        var keyDiffers = KeyDiffers();
        if (_outdated || retries || keyDiffers) StartLoad(byKey: !_outdated && !retries);
    }

    /// <summary>
    /// Rule 3, also at the driver's stop: cancels the load in flight and marks it
    /// for the next enable. Without <c>ResumeCancelledFirstLoad</c> a cancelled
    /// first load stays on demand (R14.6). The marks come first, because a load
    /// that starts while the cancellation publishes clears them.
    /// </summary>
    private void Disable()
    {
        if (!_options!.CancelWhenDisabled || StatusOf(_resource) != AsyncResourceStatus.Loading) return;
        if (_firstLoad && !_options!.ResumeCancelledFirstLoad) _startedBefore = false;
        else _outdated = true;
        _resource.Cancel();
    }

    /// <summary>Rule 5. A load that only a key difference starts is checked (R19.8).</summary>
    private void StartLoad(bool byKey)
    {
        if (byKey && _hasStartedKey)
            ReactiveDiagnostics.NoteKeyDifference(Owner, _startedKey, _currentKey, defaultComparer: _options!.Comparer is null);
        _outdated = false;
        _resource.StartForDriver();
    }

    // The equality is user code with its own context (R6.10).
    private bool KeyDiffers()
        => !_hasStartedKey || !ReactiveGraph.CompareValues(_comparer, _direct, _startedKey, _currentKey);

    private protected override void Teardown()
    {
        if (!_effective) return;
        _effective = false;
        Disable();
    }

    private protected override void DropFunctions()
    {
        _resource.LoadingEntered -= OnLoadingEntered;
        _options = null;
    }
}
