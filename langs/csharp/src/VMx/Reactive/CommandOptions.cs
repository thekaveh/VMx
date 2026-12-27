using System.Reactive;

namespace VMx.Reactive;

/// <summary>The options of the <c>Command</c> and <c>CommandOf</c> helpers (R10.1, §4.3).</summary>
internal record CommandOptions
{
    /// <summary>Explicit triggers, for inputs outside the graph (R10.6).</summary>
    public IReadOnlyList<IObservable<Unit>> Triggers { get; init; } = Array.Empty<IObservable<Unit>>();
}

/// <summary>The options of the <c>AsyncCommand</c> helper (R10.1, §4.3).</summary>
internal sealed record AsyncCommandOptions : CommandOptions
{
    /// <summary>A cancelled execution throws to its awaiter (spec/04 §10.3).</summary>
    public bool ThrowOnCancel { get; init; }
}
