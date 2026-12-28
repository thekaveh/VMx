using System.Reactive;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Commands;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Capabilities;

/// <summary>
/// Holds one current value among a fixed list of values, as a segmented control or a group of
/// option cards shows it (spec/14-capabilities.md §5, ADR-0449).
/// </summary>
/// <remarks>
/// <para>
/// The helper is standalone. It publishes nothing on a message hub: its owner forwards
/// <see cref="CurrentChanged"/> to its own property notification. It owns no view-model. Values
/// are compared with the default equality comparer of <typeparamref name="T"/>. The helper is
/// used from one thread.
/// </para>
/// <para>
/// The helper does not observe what the <c>enabled</c> delegate reads. When that changes, the
/// owner calls <see cref="RelayCommand{T}.RaiseCanExecuteChanged"/> on
/// <see cref="SelectCommand"/> and republishes its options property.
/// </para>
/// </remarks>
/// <typeparam name="T">The type of the values.</typeparam>
public sealed class ChoiceState<T> : IDisposable, INativeNodeSource
{
    private readonly T[] _values;
    private readonly Func<T, string> _label;
    private readonly Func<T, bool>? _enabled;
    private readonly Subject<T> _changes = new();
    private readonly IsolatedObservable<T> _currentChanged;

    // The position of the current value in _values.
    private int _current;

    // Changes made while a value is being delivered wait here, so every subscriber sees
    // the changes in order.
    private readonly Queue<T> _pending = new();
    private bool _emitting;
    private bool _disposed;

    // Built on first read, so a helper whose command is never read holds no trigger
    // subscription and disposal creates none.
    private RelayCommand<T>? _selectCommand;

    /// <summary>Creates a helper whose current value is the first of <paramref name="values"/>.</summary>
    /// <param name="values">The values, in order. The helper keeps a copy.</param>
    /// <param name="label">The label of a value. The default is its <see cref="object.ToString"/> text.</param>
    /// <param name="enabled">Whether a value can be selected. By default every value can.</param>
    /// <exception cref="ArgumentException">
    /// <paramref name="values"/> is null, is empty or holds a value twice.
    /// </exception>
    public ChoiceState(IReadOnlyList<T> values, Func<T, string>? label = null, Func<T, bool>? enabled = null)
        : this((Distinct(values), 0), label, enabled)
    {
    }

    /// <summary>Creates a helper whose current value is <paramref name="initial"/>.</summary>
    /// <param name="values">The values, in order. The helper keeps a copy.</param>
    /// <param name="initial">The value that is current at first. It can be a disabled value.</param>
    /// <param name="label">The label of a value. The default is its <see cref="object.ToString"/> text.</param>
    /// <param name="enabled">Whether a value can be selected. By default every value can.</param>
    /// <exception cref="ArgumentException">
    /// <paramref name="values"/> is null, is empty or holds a value twice, or <paramref name="initial"/>
    /// is not one of the values.
    /// </exception>
    public ChoiceState(IReadOnlyList<T> values, T initial, Func<T, string>? label = null, Func<T, bool>? enabled = null)
        : this(StartAt(values, initial), label, enabled)
    {
    }

    private ChoiceState((T[] Values, int Current) start, Func<T, string>? label, Func<T, bool>? enabled)
    {
        _values = start.Values;
        Values = Array.AsReadOnly(start.Values);
        _current = start.Current;
        _label = label ?? (static value => value?.ToString() ?? string.Empty);
        _enabled = enabled;
        _currentChanged = new IsolatedObservable<T>(_changes.CompletesAfterDispose(), captureCompletionFailures: true);
    }

    // A copy of values, which must hold at least one value and no value twice.
    private static T[] Distinct(IReadOnlyList<T> values)
    {
        ThrowHelper.ThrowIfNull(values, nameof(values));
        var copy = values.ToArray();
        if (copy.Length == 0) throw new ArgumentException("At least one value is needed.", nameof(values));
        for (var index = 1; index < copy.Length; index++)
        {
            if (IndexOf(copy, copy[index]) != index)
                throw new ArgumentException("The values must be distinct.", nameof(values));
        }
        return copy;
    }

    private static (T[] Values, int Current) StartAt(IReadOnlyList<T> values, T initial)
    {
        var copy = Distinct(values);
        var current = IndexOf(copy, initial);
        if (current < 0) throw new ArgumentException("The initial value must be one of the values.", nameof(initial));
        return (copy, current);
    }

    private static int IndexOf(T[] values, T value)
        => Array.FindIndex(values, item => EqualityComparer<T>.Default.Equals(item, value));

    // Current and Options are native nodes of registered reactive state (R15.1). A
    // selection is one library operation: it is refused inside an evaluation frame
    // (R5.7), and commits both nodes before it delivers (R15.2).

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, name);
    }

    private void CommitNative(string name)
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(Current) or nameof(Options))) return false;
        TrackNative(name);
        return true;
    }

    /// <summary>The values, in the order given to the constructor. The list never changes.</summary>
    public IReadOnlyList<T> Values { get; }

    /// <summary>
    /// The selected value: always one of <see cref="Values"/>. It stays readable after
    /// <see cref="Dispose"/>.
    /// </summary>
    public T Current
    {
        get
        {
            TrackNative(nameof(Current));
            return _values[_current];
        }
    }

    /// <summary>
    /// Emits the new <see cref="Current"/> once for every effective change. The stream is hot and does
    /// not replay a value to a new subscriber. A subscriber that throws stays attached, and its failure
    /// is discarded (spec/03 §3.6, ADR-0191). <see cref="Dispose"/> completes the stream.
    /// </summary>
    public IObservable<T> CurrentChanged => _currentChanged;

    /// <summary>
    /// One row for each value, in the order of <see cref="Values"/>. Each read computes the rows and
    /// returns a new list. The rows of one read describe one current value.
    /// </summary>
    public IReadOnlyList<ChoiceOption<T>> Options
    {
        get
        {
            TrackNative(nameof(Options));
            var current = _current;
            var rows = new ChoiceOption<T>[_values.Length];
            for (var index = 0; index < rows.Length; index++)
            {
                var value = _values[index];
                rows[index] = new ChoiceOption<T>(
                    value, _label(value), index == current, CanSelect(value), index == current - 1, index == current + 1);
            }
            return rows;
        }
    }

    /// <summary>
    /// Runs <see cref="Select"/> when <see cref="CanSelect"/> is true for its parameter. This helper
    /// owns the command: <see cref="Dispose"/> disposes it, and callers must not. For a reference type
    /// <typeparamref name="T"/> the command refuses a null parameter (ADR-0312).
    /// </summary>
    public RelayCommand<T> SelectCommand => _selectCommand ??= BuildSelectCommand();

    /// <summary>
    /// Returns true when <paramref name="value"/> is one of <see cref="Values"/> and is enabled. False
    /// after <see cref="Dispose"/>. The current value can be selected too: <see cref="Select"/> then does
    /// nothing.
    /// </summary>
    /// <param name="value">The value to test.</param>
    public bool CanSelect(T value) => FindSelectable(value) >= 0;

    /// <summary>
    /// Makes <paramref name="value"/> the current value and emits it. Does nothing when it is current
    /// already, when <see cref="CanSelect"/> is false for it, or after <see cref="Dispose"/>.
    /// </summary>
    /// <param name="value">The value to select.</param>
    public void Select(T value)
        => ReactiveGraph.LibraryOperation("Select()", LibraryOperationKind.Publication, (Self: this, Value: value),
            static s => s.Self.SelectCore(s.Value));

    private void SelectCore(T value)
    {
        var index = FindSelectable(value);
        // The enabled delegate is user code: it may have selected this value or disposed the helper.
        if (index < 0 || _disposed || index == _current) return;
        _current = index;
        // A re-entrant change commits its native nodes here too, before its value waits.
        CommitNative(nameof(Current));
        CommitNative(nameof(Options));
        _pending.Enqueue(_values[index]);
        if (_emitting) return;
        _emitting = true;
        try
        {
            while (_pending.Count > 0) _changes.OnNext(_pending.Dequeue());
        }
        finally
        {
            _emitting = false;
        }
    }

    /// <summary>
    /// Disposes the select command if it was read, then completes <see cref="CurrentChanged"/>. Both
    /// steps run, and the first failure is rethrown. <see cref="Current"/> keeps its value, and
    /// <see cref="Select"/> does nothing from then on. A second call does nothing.
    /// </summary>
    public void Dispose() => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
        static self => self.DisposeCore());

    private void DisposeCore()
    {
        if (_disposed) return;
        _disposed = true;
        // No option is enabled from now on, so a frame that read Options runs again.
        CommitNative(nameof(Options));
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        _pending.Clear();
        // A throwing observer must not skip a later step. Run every step, then
        // rethrow the first failure.
        ExceptionDispatchInfo? firstError = null;
        if (_selectCommand is not null) FirstFailure.Capture(ref firstError, _selectCommand.Dispose);
        FirstFailure.Capture(ref firstError, _changes.OnCompleted);
        firstError ??= _currentChanged.TakeCompletionFailure();
        FirstFailure.Capture(ref firstError, _changes.Dispose);
        firstError?.Throw();
    }

    // The position of value when it can be selected, or -1.
    private int FindSelectable(T value)
    {
        if (_disposed) return -1;
        var index = IndexOf(_values, value);
        return index < 0 || _enabled is null || _enabled(_values[index]) ? index : -1;
    }

    // A command read after disposal is built without the disposed trigger
    // subject and disposed at once, so it is inert like the others (ADR-0068).
    private RelayCommand<T> BuildSelectCommand()
    {
        var builder = RelayCommand<T>.Builder().UntrackedPredicate().Predicate(CanSelect).Task(Select);
        if (!_disposed) builder = builder.Triggers(_changes.Select(static _ => Unit.Default));
        var command = builder.Build();
        if (_disposed) command.Dispose();
        return command;
    }
}
