namespace VMx.Reactive;

/// <summary>
/// The owner of a node, a command or a reaction: a view-model's registered
/// state (proposal R3). The graph knows nothing else about view-models.
/// </summary>
internal interface INodeOwner
{
    /// <summary>
    /// True once the owner has published Disposed: its writes are ignored, its
    /// nodes evaluate nothing and its queued entries are dropped (R6.2, R9.5).
    /// </summary>
    bool Disposing { get; }

    /// <summary><c>&lt;Class&gt;(&lt;vm name&gt;)</c>, which names the owner's entries (R9.6).</summary>
    string Label { get; }

    /// <summary>
    /// The owner's development switch: the switch of its hub (R19.11). It
    /// decides the drain bound of a drain whose bound owner this is, unless
    /// <see cref="ReactiveGraph.DevelopmentDiagnostics"/> overrides it.
    /// </summary>
    bool DevelopmentDiagnostics { get; }

    /// <summary>The object that a diagnostic names as the owner (R19.4).</summary>
    object Target { get; }
}
