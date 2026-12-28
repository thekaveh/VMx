using VMx.Commands;

namespace VMx.Reactive;

/// <summary>
/// What the <c>VMx.Notifications</c> assembly calls for the native nodes and
/// the commands of its view-models (R10.10, R15.1, R15.2). With <see cref="INativeNodeSource"/>, it is
/// the only part of the reactive layer that the assembly uses, so the rest of
/// the layer can change within a VMx major.
/// </summary>
/// <remarks>Used by VMx.Notifications (ADR-0486), which accepts only the VMx major it was built against (ADR-0411): keep these members within the major.</remarks>
internal static class NotificationNodes
{
    /// <summary>The switch of native tracking. A getter reads it first, so it costs one read while the switch is off.</summary>
    internal static bool Active => ReactiveGraph.NativeTracking;

    /// <summary>
    /// Records a read of the native node <paramref name="name"/> of
    /// <paramref name="source"/> in the running frame. The caller checked
    /// <see cref="Active"/> and the disposal.
    /// </summary>
    internal static void Track(object source, string name) => NativeNodes.Track(source, name);

    /// <summary>
    /// Commits the native nodes <paramref name="names"/> of
    /// <paramref name="source"/> where it stored their new values, before it
    /// delivers (R15.2).
    /// </summary>
    internal static void Commit(object source, string[] names)
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(source, names);
    }

    /// <summary>Drops the native nodes of <paramref name="source"/>, which was disposed (R15.1).</summary>
    internal static void Drop(object source)
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(source);
    }

    /// <summary>The builder of a command that these view-models build for themselves: its predicate runs untracked (R10.10).</summary>
    internal static RelayCommandBuilder Command() => RelayCommand.Builder().UntrackedPredicate();

    /// <summary>
    /// Runs <paramref name="body"/> as one library publication (R15.2). With an
    /// <paramref name="operation"/> name it is refused inside an evaluation
    /// frame (R5.7). With <paramref name="streamFed"/>, a failure of its drain
    /// does not reach the caller: a timer or a stream caused it.
    /// </summary>
    internal static void Publish<TState>(string? operation, TState state, Action<TState> body, bool streamFed)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication, state, body, streamFed);
}
