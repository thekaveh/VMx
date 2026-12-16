namespace VMx.Internal;

/// <summary>Test-only probe points of <see cref="LateChildStarts"/>.</summary>
internal enum LateChildStage
{
    /// <summary>An add attached the child with a start record and has not started it.</summary>
    Attached,

    /// <summary>An add read the child Destructed and is about to start it.</summary>
    Starting,

    /// <summary>The walk waits for an add to finish its start attempt.</summary>
    WalkWaitingOnAdd,

    /// <summary>A construct walk ended its scope (the probe's child is the container).</summary>
    WalkEnded,

    /// <summary>
    /// The commit step is about to take the membership gate (the probe's child
    /// is the container).
    /// </summary>
    Sealing,
}
