using System.Windows.Input;
using VMx.Commands;
using VMx.Components;
using VMx.Forwarding;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Tests.Reactive;

// R10, R15.1: support for the phase 4 tests of tracked predicates and of the
// helpers that create and own a command.

/// <summary>The base of a test class whose tests run with both switches on (proposal §7.1); see <see cref="NativeTrackingTests"/>.</summary>
public abstract class TrackedCommandTests : NativeTrackingTests
{
    protected TrackedCommandTests() => ReactiveGraph.TrackedPredicates = true;
}

/// <summary>A view-model with one registered state <c>Open</c>, true at first.</summary>
internal sealed class GateVM : RegisteringVM
{
    private readonly State<bool> _open;

    internal GateVM(IMessageHub hub, string name = "gate") : base(name, hub) => _open = ObservableState(nameof(Open), true);

    public bool Open
    {
        get => _open.Value;
        set => _open.Value = value;
    }

    /// <summary>The number of nodes and frames that read <c>Open</c>.</summary>
    internal int Observers => ((IReactiveHost)this).Registry!.Find(nameof(Open))!.Value.Node.Observers.Count;
}

/// <summary>The prototype's <c>Editor</c>: registered state and one helper command of each kind.</summary>
internal sealed class EditorVM : RegisteringVM
{
    private readonly State<string> _text;
    private readonly State<bool> _locked;
    private readonly State<string> _note;

    internal EditorVM(IMessageHub hub, string name = "editor") : base(name, hub)
    {
        _text = ObservableState(nameof(Text), "");
        _locked = ObservableState(nameof(Locked), false);
        _note = ObservableState(nameof(Note), "");
        Save = Command(() => { }, () => Text.Length > 0 && !Locked);
        Pick = CommandOf<string>(_ => { }, choice => choice == "a" ? Text.Length > 0 : !Locked);
        Throwing = Command(() => { }, () => Locked ? throw new InvalidOperationException("locked") : Text == "go");
    }

    public string Text
    {
        get => _text.Value;
        set => _text.Value = value;
    }

    public bool Locked
    {
        get => _locked.Value;
        set => _locked.Value = value;
    }

    public string Note
    {
        get => _note.Value;
        set => _note.Value = value;
    }

    internal RelayCommand Save { get; }

    internal RelayCommand<string> Pick { get; }

    internal RelayCommand Throwing { get; }
}

/// <summary>A forwarding decorator whose helpers create commands on the wrapped view-model (R10.1, ADR-0151).</summary>
internal sealed class FaceVM(IComponentVM<int> wrapped) : ForwardingComponentVM<int>(wrapped)
{
}

/// <summary>Counts the raises of a command, and calls <c>onRaise</c> at each one.</summary>
internal sealed class RaiseCounter
{
    internal RaiseCounter(ICommand command, Action? onRaise = null)
        => command.CanExecuteChanged += (_, _) =>
        {
            Count++;
            onRaise?.Invoke();
        };

    internal int Count { get; private set; }
}

/// <summary>A command that is no VMx class: its result and its raises are the test's.</summary>
internal sealed class ForeignCommand : ICommand
{
    private EventHandler? _handlers;

    public event EventHandler? CanExecuteChanged
    {
        add => _handlers += value;
        remove => _handlers -= value;
    }

    internal bool Allowed { get; set; } = true;

    internal int Handlers => _handlers?.GetInvocationList().Length ?? 0;

    public bool CanExecute(object? parameter) => Allowed;

    public void Execute(object? parameter)
    {
    }

    internal void Raise() => _handlers?.Invoke(this, EventArgs.Empty);
}

internal static class CommandSupport
{
    /// <summary>True when <paramref name="command"/>, which takes no parameter, can execute now.</summary>
    internal static bool Allowed(this ICommand command) => command.CanExecute(null);

    /// <summary>The part of <paramref name="command"/> that tracks its predicate.</summary>
    internal static ITrackedCommand Tracked(this ICommand command)
        => command as ITrackedCommand ?? ((RelayCommand)command).Tracking;

    /// <summary>The nodes in the dependency set of <paramref name="command"/>, or none before its first evaluation (R10.2).</summary>
    internal static ReactiveNode[] Dependencies(this ITrackedCommand command)
        => command.Frame(owner: null)?.Sources.ToArray() ?? [];
}
