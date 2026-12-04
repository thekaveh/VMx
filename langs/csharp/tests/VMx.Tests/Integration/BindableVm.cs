// docs-snippet:start xaml-adapter
using System.ComponentModel;
using System.Reactive.Concurrency;
using System.Reactive.Linq;
using VMx.Commands;
using VMx.Components;
using VMx.Lifecycle;

// docs-snippet:end xaml-adapter
namespace VMx.Tests.Integration;

// docs-snippet:start xaml-adapter
/// <summary>
/// Binds a borrowed <see cref="ComponentVM{M}"/> to XAML. The VM's creator
/// constructs and disposes it; this adapter only observes it.
/// </summary>
public sealed class BindableVm<M> : INotifyPropertyChanged, IDisposable
{
    private readonly ComponentVM<M> _vm;
    private readonly IDisposable _subscription;

    /// <param name="vm">The VM to show.</param>
    /// <param name="host">
    /// The UI thread's scheduler, for example a
    /// <see cref="SynchronizationContextScheduler"/> created on the UI thread.
    /// </param>
    public BindableVm(ComponentVM<M> vm, IScheduler host)
    {
        _vm = vm;
        // ComponentVM<M> implements INotifyPropertyChanged: it raises Model on
        // assignment, and Status and IsConstructed on every lifecycle
        // transition, on the thread that made the change. Forward each
        // notification on the UI thread. Hub messages are not forwarded: the
        // hub carries status changes as ConstructionStatusChangedMessage, not
        // as a Status PropertyChanged, and its Model message would notify a
        // second time.
        _subscription = Observable
            .FromEventPattern<PropertyChangedEventHandler, PropertyChangedEventArgs>(
                handler => vm.PropertyChanged += handler,
                handler => vm.PropertyChanged -= handler)
            .ObserveOn(host)
            .Subscribe(change => PropertyChanged?.Invoke(this, change.EventArgs));
    }

    /// <summary>The VM's model; assigning it replaces the VM's model.</summary>
    public M Model
    {
        get => _vm.Model;
        set => _vm.Model = value;
    }

    /// <summary>The VM's name.</summary>
    public string Name => _vm.Name;

    /// <summary>The VM's lifecycle status.</summary>
    public ConstructionStatus Status => _vm.Status;

    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>Stops observing the VM without changing its lifecycle.</summary>
    public void Dispose() => _subscription.Dispose();
}

/// <summary>
/// The data context for one note: the adapter that shows it and the command
/// that the Save button runs. Both are borrowed, as the adapter is.
/// </summary>
public sealed class BindableScreen<M>
{
    /// <param name="note">The adapter that shows the note.</param>
    /// <param name="save">The command that the Save button runs.</param>
    public BindableScreen(BindableVm<M> note, RelayCommand save)
    {
        Note = note;
        SaveCommand = save;
    }

    /// <summary>The adapter that shows the note.</summary>
    public BindableVm<M> Note { get; }

    /// <summary>The command that the Save button runs.</summary>
    public RelayCommand SaveCommand { get; }
}
// docs-snippet:end xaml-adapter
