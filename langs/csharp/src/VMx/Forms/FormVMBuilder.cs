using VMx.Builders;
using VMx.Internal;
using VMx.Services;

namespace VMx.Forms;

/// <summary>
/// Immutable fluent builder for <see cref="FormVM{TM}"/>.
/// Each setter returns a new builder instance (BLD-001).
/// <see cref="Build"/> validates required fields and raises
/// <see cref="BuilderValidationException"/> on failure (BLD-002).
/// See ADR-0035 §2 FV1 / FV2 and spec/10-builders.md §3.
/// Use <c>FormVM&lt;TM&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="TM">
/// Domain model type. Record types are recommended for structural equality, but a
/// record's synthesized equality compares a collection field by reference. Under the
/// default snapshotter such a form is dirty at once, so override <c>Equals</c> and
/// <c>GetHashCode</c> to compare the collection element by element.
/// </typeparam>
public sealed class FormVMBuilder<TM>
    where TM : notnull
{
    // The builder state. `Initial` is held as given; `InitialSet` records whether
    // it was set, because `TM` may be any non-null type (ADR-0035).
    private sealed record State
    {
        public TM? Initial { get; init; }
        public bool InitialSet { get; init; }
        public Func<TM, Task>? Persister { get; init; }
        public IMessageHub? Hub { get; init; }
        public bool Strict { get; init; }
        public Func<TM, TM>? Snapshotter { get; init; }
        public Dictionary<string, Func<TM, string?>> Validators { get; init; } = new();
        public Func<TM, IReadOnlyDictionary<string, string?>>? ModelValidator { get; init; }
        public Func<TM, TM>? ResetOnApproved { get; init; }
    }

    private readonly State _state;

    /// <summary>Empty starting builder.</summary>
    public static readonly FormVMBuilder<TM> Empty = new(new State());

    private FormVMBuilder(State state) => _state = state;

    // ── Fluent setters ───────────────────────────────────────────────────────

    /// <summary>Sets the required initial domain model.</summary>
    public FormVMBuilder<TM> Initial(TM initial) => new(_state with { Initial = initial, InitialSet = true });

    /// <summary>Sets the required async persister delegate <c>(model) -&gt; Task</c>.</summary>
    public FormVMBuilder<TM> Persister(Func<TM, Task> persister)
        => new(_state with { Persister = persister ?? _state.Persister });

    /// <summary>
    /// C#-only convenience: wires the typed-interface persister overload by
    /// delegating to the <see cref="Func{TM, Task}"/> form via
    /// <see cref="IFormPersister{TM}.PersistAsync"/>.
    /// </summary>
    public FormVMBuilder<TM> WithFormPersister(IFormPersister<TM> persister)
    {
        ThrowHelper.ThrowIfNull(persister, nameof(persister));
        return new(_state with { Persister = model => persister.PersistAsync(model) });
    }

    /// <summary>Sets the optional message hub (default: <see cref="NullMessageHub.Instance"/>).</summary>
    public FormVMBuilder<TM> Hub(IMessageHub hub) => new(_state with { Hub = hub ?? _state.Hub });

    /// <summary>
    /// Enables strict mode: <c>ApproveCommand.CanExecute()</c> returns
    /// <c>false</c> when <see cref="FormVM{TM}.IsDirty"/> is <c>false</c>.
    /// Default: <c>false</c>.
    /// </summary>
    public FormVMBuilder<TM> Strict(bool strict) => new(_state with { Strict = strict });

    /// <summary>
    /// Sets a custom snapshot function (default: a deep clone via a
    /// <see cref="System.Text.Json"/> round-trip; inject this as the escape
    /// hatch for models JSON cannot round-trip).
    /// </summary>
    public FormVMBuilder<TM> Snapshotter(Func<TM, TM> snapshotter)
        => new(_state with { Snapshotter = snapshotter ?? _state.Snapshotter });

    /// <summary>Registers a field validator. The returned builder is a new instance.</summary>
    public FormVMBuilder<TM> Validator(string field, Func<TM, string?> validator)
    {
        var validators = new Dictionary<string, Func<TM, string?>>(_state.Validators)
        {
            [field] = validator,
        };
        return new(_state with { Validators = validators });
    }

    /// <summary>Registers a model-level validator returning field-name errors.</summary>
    public FormVMBuilder<TM> ModelValidator(
        Func<TM, IReadOnlyDictionary<string, string?>> modelValidator)
        => new(_state with { ModelValidator = modelValidator ?? _state.ModelValidator });

    /// <summary>
    /// Sets an optional post-persist callback that derives the next pristine
    /// model from the captured approved value.
    /// </summary>
    public FormVMBuilder<TM> ResetOnApproved(Func<TM, TM> resetOnApproved)
        => new(_state with { ResetOnApproved = resetOnApproved ?? _state.ResetOnApproved });

    // ── Build ────────────────────────────────────────────────────────────────

    /// <summary>
    /// Validates required fields and constructs a <see cref="FormVM{TM}"/>.
    /// </summary>
    /// <exception cref="BuilderValidationException">
    /// Thrown when <c>Initial</c> or <c>Persister</c> has not been set.
    /// </exception>
#if NET8_0_OR_GREATER
    [System.Diagnostics.CodeAnalysis.RequiresUnreferencedCode(FormVMTrimming.DefaultSnapshotterMessage)]
    [System.Diagnostics.CodeAnalysis.RequiresDynamicCode(FormVMTrimming.DefaultSnapshotterMessage)]
#endif
    public FormVM<TM> Build()
    {
        if (!_state.InitialSet) throw new BuilderValidationException("Initial");
        BuilderValidationException.Require(_state.Persister, "Persister");

        return new FormVM<TM>(
            _state.Initial!,
            _state.Persister,
            _state.Hub,
            _state.Strict,
            _state.Snapshotter,
            _state.Validators,
            _state.ModelValidator,
            _state.ResetOnApproved);
    }

    /// <summary>
    /// Like <see cref="Build"/>, but requires <c>Snapshotter</c> and never reaches the
    /// reflection-based default snapshotter, so it is safe in a trimmed or NativeAOT app.
    /// </summary>
    /// <exception cref="BuilderValidationException">
    /// Thrown when <c>Initial</c>, <c>Persister</c> or <c>Snapshotter</c> has not been set.
    /// </exception>
    public FormVM<TM> BuildWithSnapshotter()
    {
        if (!_state.InitialSet) throw new BuilderValidationException("Initial");
        BuilderValidationException.Require(_state.Persister, "Persister");
        BuilderValidationException.Require(_state.Snapshotter, "Snapshotter");

        return new FormVM<TM>(
            _state.Snapshotter,
            _state.Initial!,
            _state.Persister,
            _state.Hub,
            _state.Strict,
            _state.Validators,
            _state.ModelValidator,
            _state.ResetOnApproved);
    }
}
