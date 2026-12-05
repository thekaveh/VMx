using VMx.Components;

namespace VMx.Internal;

/// <summary>
/// The construct walk shared by composites and groups: the membership
/// snapshot, then (with auto-construct-on-add) each child added while the walk
/// runs (spec/02 §6, spec/06 §5.1).
/// </summary>
internal static class ContainerConstructWalk
{
    /// <summary>
    /// Enumerates lazily, so the walk sees children added while it waits on a
    /// background child. The walk never starts a late child. A late child
    /// whose add registered a start record in this <paramref name="walk"/> is
    /// added to <paramref name="joined"/>: the walk waits for the add's start
    /// attempt, then joins it, so one whose own construction failed rolls the
    /// container back while it is still a member. A failed add undoes its
    /// attach before the walk sees the attempt end, so its child is not
    /// counted (ADR-0186). A late child without a record was not started by an
    /// add, so the walk skips it. The scope stays open after the last scan:
    /// <see cref="SealOrNextLate"/> joins a child added after it, and
    /// commits the Constructed state under the membership gate.
    /// </summary>
    internal static IEnumerable<IComponentVM> Enumerate<VM>(
        Func<VM[]> snapshot,
        bool includeLate,
        ISet<IComponentVM> joined,
        ISet<IComponentVM> visited,
        LateChildStarts.Walk walk)
        where VM : class, IComponentVM
    {
        var initial = snapshot();
        visited.UnionWith(initial);
        foreach (var child in initial) yield return child;
        if (!includeLate) yield break;
        while (true)
        {
            var late = snapshot().FirstOrDefault(child => !visited.Contains(child));
            if (late is null) yield break;
            visited.Add(late);
            if (!walk.Take(late)) continue;
            joined.Add(late);
            yield return late;
        }
    }

    /// <summary>
    /// The construct walk's commit step. Under <paramref name="gate"/>, the
    /// membership gate, it returns the next unvisited member that an add
    /// started (it has a start record in <paramref name="walk"/>), which the
    /// walk then joins. Without one, it commits the Constructed state through
    /// <paramref name="commit"/> in the same gated section, so an add reads
    /// either Constructing (and is joined) or Constructed, then ends the walk's
    /// scope and returns null (spec/02 §6, spec/06 §5.1).
    /// </summary>
    internal static IComponentVM? SealOrNextLate<VM>(
        object gate,
        IEnumerable<VM> members,
        ISet<IComponentVM> joined,
        ISet<IComponentVM> visited,
        LateChildStarts.Walk walk,
        Action commit)
        where VM : class, IComponentVM
    {
        walk.ProbeSealing();
        lock (gate)
        {
            foreach (var child in members)
            {
                if (!visited.Add(child)) continue;
                if (!walk.Take(child)) continue;
                joined.Add(child);
                return child;
            }
            commit();
        }
        walk.End();
        return null;
    }
}
