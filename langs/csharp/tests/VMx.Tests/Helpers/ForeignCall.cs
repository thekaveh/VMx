using FluentAssertions;
using VMx.Internal;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Tests.Helpers;

/// <summary>
/// Runs one call on its own thread and keeps its failure, so a test can tell
/// whether the call waits in the wait-for graph (spec/03 §4.1).
/// </summary>
public sealed class ForeignCall
{
    private readonly Thread _thread;

    public ForeignCall(Action call)
    {
        _thread = new Thread(() =>
        {
            try { call(); }
            catch (Exception error) { Error = error; }
        })
        { IsBackground = true };
        _thread.Start();
    }

    public Exception? Error { get; private set; }

    public int ThreadId => _thread.ManagedThreadId;

    public bool Returned => !_thread.IsAlive;

    /// <summary>Returns true once the call waits, or false once it returned.</summary>
    public bool Waits()
    {
        var waits = false;
        SpinWait.SpinUntil(
            () => (waits = WaitForGraph.Shared.IsWaitingForTesting(ThreadId)) || Returned,
            HangGuard).Should().BeTrue("the call waits or returns");
        return waits;
    }

    /// <summary>Waits until the call returned.</summary>
    public void Join() => _thread.Join(HangGuard).Should().BeTrue("the call must not hang");
}
