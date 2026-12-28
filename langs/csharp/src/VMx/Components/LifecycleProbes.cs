namespace VMx.Components;

/// <summary>
/// Test-only lifecycle probes of one <see cref="ComponentVMBase"/>. A test sets a
/// probe to run code at an exact point of a lifecycle transition; production code
/// never sets one. <see cref="ComponentVMBase"/> creates this holder on the first
/// probe set, so a view-model that no test probes holds none (#1934).
/// </summary>
internal sealed class LifecycleProbes
{
    internal Action? AfterHookLeaseReleased;
    internal Action? ConstructOrJoin;
    internal Action? DestructOrJoin;
    internal Action? AfterLifecycleWaitWoken;
    internal Action? AfterStatusCommitted;
    internal Action? BeforeCommitUnlessDisposing;
}
