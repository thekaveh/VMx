namespace VMx.Reactive;

/// <summary>
/// A write, an invalidation or <c>Change</c> inside an evaluation frame (R6.2,
/// R16.7). Nothing is applied.
/// </summary>
internal sealed class ReactiveWriteException : InvalidOperationException
{
    /// <summary>Initializes the exception with its message.</summary>
    internal ReactiveWriteException(string message) : base(message)
    {
    }
}

/// <summary>A node read during its own evaluation (R16.8).</summary>
internal sealed class ReactiveCycleException : InvalidOperationException
{
    /// <summary>Initializes the exception with its message.</summary>
    internal ReactiveCycleException(string message) : base(message)
    {
    }
}

/// <summary>One drain processed one entry more often than the development bound allows (R9.6, R16.9).</summary>
internal sealed class ReactiveOverflowException : InvalidOperationException
{
    /// <summary>Initializes the exception with its message.</summary>
    internal ReactiveOverflowException(string message) : base(message)
    {
    }
}
