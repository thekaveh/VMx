namespace VMx.Components;

/// <summary>
/// One-shot transaction returned by an old parent while a new parent attempts
/// to take ownership of a child.
/// </summary>
internal sealed class ParentTransferToken
{
    private readonly Action _commit;
    private readonly Action _rollback;
    private bool _finished;

    internal ParentTransferToken(Action commit, Action rollback)
    {
        _commit = commit;
        _rollback = rollback;
    }

    internal void Commit()
    {
        if (_finished) throw new InvalidOperationException("Parent transfer token is already finished.");
        _finished = true;
        _commit();
    }

    internal void Rollback()
    {
        if (_finished) throw new InvalidOperationException("Parent transfer token is already finished.");
        _finished = true;
        _rollback();
    }
}
