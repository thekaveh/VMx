using System.Reactive.Concurrency;
using System.Reactive.Disposables;
using FluentAssertions;
using VMx.Services;

namespace VMx.Tests.Helpers;

/// <summary>
/// Runs foreground work at once and queues background work until a test runs it.
/// An exception from a work item propagates, unless <c>ignore</c> matches it
/// (the item is then dropped) or <c>collectErrors</c> is set (it goes to <see cref="Errors"/>).
/// </summary>
public sealed class QueueDispatcher : IDispatcher, IScheduler
{
    private readonly object _gate = new();
    private readonly List<Action> _work = new();
    private readonly Func<Exception, bool>? _ignore;
    private readonly bool _collectErrors;

    public QueueDispatcher(Func<Exception, bool>? ignore = null, bool collectErrors = false)
    {
        _ignore = ignore;
        _collectErrors = collectErrors;
    }

    public List<Exception> Errors { get; } = new();
    public IScheduler Foreground => ImmediateScheduler.Instance;
    public IScheduler Background => this;
    public DateTimeOffset Now => DateTimeOffset.UtcNow;

    public IDisposable Schedule<TState>(TState state, Func<IScheduler, TState, IDisposable> action)
    {
        lock (_gate) _work.Add(() => action(this, state));
        return Disposable.Empty;
    }

    public IDisposable Schedule<TState>(
        TState state, TimeSpan dueTime, Func<IScheduler, TState, IDisposable> action)
        => Schedule(state, action);

    public IDisposable Schedule<TState>(
        TState state, DateTimeOffset dueTime, Func<IScheduler, TState, IDisposable> action)
        => Schedule(state, action);

    public void RunFirst() => Run(first: true);

    public void RunLast() => Run(first: false);

    /// <summary>
    /// Runs the first queued item once one is queued: a child turns
    /// <c>Constructing</c> before its background work is scheduled.
    /// </summary>
    public void RunFirstWhenQueued(TimeSpan bound)
    {
        SpinWait.SpinUntil(() => { lock (_gate) return _work.Count > 0; }, bound)
            .Should().BeTrue("background work is queued");
        RunFirst();
    }

    public void RunAll()
    {
        while (true)
        {
            lock (_gate)
            {
                if (_work.Count == 0) return;
            }
            RunFirst();
        }
    }

    private void Run(bool first)
    {
        Action work;
        lock (_gate)
        {
            var index = first ? 0 : _work.Count - 1;
            work = _work[index];
            _work.RemoveAt(index);
        }
        try { work(); }
        catch (Exception error) when (_ignore?.Invoke(error) == true) { }
        catch (Exception error) when (_collectErrors) { lock (_gate) Errors.Add(error); }
    }
}
