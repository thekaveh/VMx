using System.Collections.Specialized;
using System.Reactive.Linq;
using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// A structural call on a group or composite made during that container's own
/// publication fails before it mutates anything, and a batch's Reset waits for
/// an open membership transaction (spec/06 §4.1 and §4.2, spec/07 §1.1 and §5,
/// ADR-0264, ADR-0266): GRP-018 and COMP-055.
/// </summary>
public class COMP_055_GRP_018_NestedStructuralCalls_Tests
{
    private static readonly TestDispatcher Dispatcher = new();

    /// <summary>What a subscriber saw of its refused nested call.</summary>
    private sealed record NestedOutcome(
        Exception? Error,
        IReadOnlyList<IComponentVM> Before,
        IReadOnlyList<IComponentVM> After);

    private static ComponentVM<string> Child(MessageHub hub, string name, Action? onConstruct = null)
    {
        var builder = ComponentVM<string>.Builder().Name(name).Services(hub, Dispatcher).Model(name);
        return (onConstruct is null ? builder : builder.OnConstruct(onConstruct)).Build();
    }

    private static GroupVM<IComponentVM> Group(MessageHub hub, bool autoConstructOnAdd = false)
        => GroupVM<IComponentVM>.Builder().Name("g").Services(hub, Dispatcher)
            .AutoConstructOnAdd(autoConstructOnAdd).Children(() => []).Build();

    private static CompositeVM<IComponentVM> Composite(MessageHub hub, bool autoConstructOnAdd = false)
        => CompositeVM<IComponentVM>.Builder().Name("p").Services(hub, Dispatcher)
            .AutoConstructOnAdd(autoConstructOnAdd).Children(() => []).Build();

    private static (GroupVM<IComponentVM> Group, ComponentVM<string>[] Children) ConstructedGroup(
        MessageHub hub, bool autoConstructOnAdd = false)
    {
        var children = new[] { Child(hub, "x"), Child(hub, "y"), Child(hub, "w") };
        var group = Group(hub, autoConstructOnAdd);
        foreach (var child in children) group.Add(child);
        group.Construct();
        return (group, children);
    }

    private static (CompositeVM<IComponentVM> Composite, ComponentVM<string>[] Children) ConstructedComposite(
        MessageHub hub, bool autoConstructOnAdd = false)
    {
        var children = new[] { Child(hub, "x"), Child(hub, "y"), Child(hub, "w") };
        var composite = Composite(hub, autoConstructOnAdd);
        foreach (var child in children) composite.Add(child);
        composite.Construct();
        return (composite, children);
    }

    private static List<CollectionChangedMessage<IComponentVM>> HubMessages(MessageHub hub, object sender)
    {
        var messages = new List<CollectionChangedMessage<IComponentVM>>();
        hub.Messages.OfType<CollectionChangedMessage<IComponentVM>>()
            .Where(message => ReferenceEquals(message.Sender, sender))
            .Subscribe(messages.Add);
        return messages;
    }

    private static Exception? Attempt(Action call)
    {
        try
        {
            call();
            return null;
        }
        catch (Exception error)
        {
            return error;
        }
    }

    /// <summary>
    /// Runs <paramref name="outer"/> on <paramref name="container"/> with a
    /// subscriber that, on the first event, calls <paramref name="remove"/> with
    /// <paramref name="w"/> and records the error and the members around that call.
    /// </summary>
    private static NestedOutcome RunWithNestedRemove(
        INotifyCollectionChanged container,
        Func<IReadOnlyList<IComponentVM>> snapshot,
        Action<IComponentVM> remove,
        IComponentVM w,
        Action outer)
    {
        Exception? error = null;
        IReadOnlyList<IComponentVM>? before = null;
        IReadOnlyList<IComponentVM>? after = null;
        var entered = false;
        NotifyCollectionChangedEventHandler subscriber = (_, _) =>
        {
            if (entered) return;
            entered = true;
            before = snapshot();
            error = Attempt(() => remove(w));
            after = snapshot();
        };
        container.CollectionChanged += subscriber;
        try
        {
            outer();
        }
        finally
        {
            container.CollectionChanged -= subscriber;
        }
        return new NestedOutcome(
            error,
            before ?? throw new InvalidOperationException("The subscriber never ran."),
            after ?? throw new InvalidOperationException("The subscriber never ran."));
    }

    /// <summary>Applies one hub message to a mirror of the container, as a consumer does.</summary>
    private static void Apply(List<IComponentVM> mirror, CollectionChangedMessage<IComponentVM> message)
    {
        switch (message.Action)
        {
            case NotifyCollectionChangedAction.Add:
                mirror.InsertRange(message.NewIndex, message.NewItems);
                break;
            case NotifyCollectionChangedAction.Remove:
                mirror.RemoveRange(message.OldIndex, message.OldItems.Count);
                break;
            case NotifyCollectionChangedAction.Move:
                var moved = mirror[message.OldIndex];
                mirror.RemoveAt(message.OldIndex);
                mirror.Insert(message.NewIndex, moved);
                break;
            case NotifyCollectionChangedAction.Reset:
                mirror.Clear();
                break;
            default:
                throw new InvalidOperationException($"Unexpected action {message.Action}.");
        }
    }

    /// <summary>
    /// The refused nested call raised the "membership transaction" error and
    /// changed nothing, the hub carries only the outer change, and a mirror that
    /// applies the hub messages in arrival order ends equal to the container.
    /// </summary>
    private static void AssertNestedCallRefused(
        NestedOutcome outcome,
        IReadOnlyList<CollectionChangedMessage<IComponentVM>> messages,
        NotifyCollectionChangedAction outerAction,
        IReadOnlyList<IComponentVM> membersBeforeOuter,
        IReadOnlyList<IComponentVM> membersAfterOuter)
    {
        outcome.Error.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("membership transaction");
        outcome.After.Should().Equal(outcome.Before, "the refused call changes nothing");
        messages.Should().ContainSingle("the hub carries only the outer change")
            .Which.Action.Should().Be(outerAction);
        var mirror = membersBeforeOuter.ToList();
        foreach (var message in messages) Apply(mirror, message);
        mirror.Should().Equal(membersAfterOuter, "the mirror ends equal to the container");
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Nested_Remove_During_Group_Remove_Publication_Is_Refused()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub);
        var messages = HubMessages(hub, g);
        var before = g.Snapshot().ToList();
        var outcome = RunWithNestedRemove(
            g, () => g.Snapshot(), child => g.Remove(child), c[2], () => g.Remove(c[0]));
        AssertNestedCallRefused(
            outcome, messages, NotifyCollectionChangedAction.Remove, before, g.Snapshot());
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Nested_Remove_During_Group_RemoveAt_Publication_Is_Refused()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub);
        var messages = HubMessages(hub, g);
        var before = g.Snapshot().ToList();
        var outcome = RunWithNestedRemove(
            g, () => g.Snapshot(), child => g.Remove(child), c[2], () => g.RemoveAt(0));
        AssertNestedCallRefused(
            outcome, messages, NotifyCollectionChangedAction.Remove, before, g.Snapshot());
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Nested_Remove_During_Group_Clear_Publication_Is_Refused()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub);
        var messages = HubMessages(hub, g);
        var before = g.Snapshot().ToList();
        var outcome = RunWithNestedRemove(
            g, () => g.Snapshot(), child => g.Remove(child), c[2], () => g.Clear());
        AssertNestedCallRefused(
            outcome, messages, NotifyCollectionChangedAction.Reset, before, g.Snapshot());
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Nested_Remove_During_Group_Move_Publication_Is_Refused()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub);
        var messages = HubMessages(hub, g);
        var before = g.Snapshot().ToList();
        var outcome = RunWithNestedRemove(
            g, () => g.Snapshot(), child => g.Remove(child), c[2], () => g.Move(0, 2));
        AssertNestedCallRefused(
            outcome, messages, NotifyCollectionChangedAction.Move, before, g.Snapshot());
    }

    [Fact, Trait("Conformance", "COMP-055")]
    public void COMP_055_Nested_Remove_During_Composite_Move_Publication_Is_Refused()
    {
        using var hub = new MessageHub();
        var p = Composite(hub);
        var c = new[] { Child(hub, "x"), Child(hub, "y"), Child(hub, "w") };
        foreach (var child in c) p.Add(child);
        p.Construct();
        var messages = HubMessages(hub, p);
        var before = p.Snapshot().ToList();
        var outcome = RunWithNestedRemove(
            p, () => p.Snapshot(), child => p.Remove(child), c[2], () => p.Move(0, 2));
        AssertNestedCallRefused(
            outcome, messages, NotifyCollectionChangedAction.Move, before, p.Snapshot());
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Batch_Reset_Raised_With_No_Transaction_Open_Refuses_A_Nested_Remove()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub);
        var messages = HubMessages(hub, g);
        var batch = g.BatchUpdate();
        g.Move(0, 2);
        var resets = 0;
        Exception? refusal = null;
        g.CollectionChanged += (_, e) =>
        {
            if (e.Action != NotifyCollectionChangedAction.Reset) return;
            resets++;
            refusal = Attempt(() => g.Remove(c[2]));
        };
        // No transaction is open when the batch closes, so the Reset opens one and
        // the subscriber's nested Remove is refused before it mutates anything (ADR-0266).
        batch.Dispose();

        resets.Should().Be(1);
        refusal.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("membership transaction");
        messages.Should().ContainSingle("the hub carries only the Reset")
            .Which.Action.Should().Be(NotifyCollectionChangedAction.Reset);
        g.Snapshot().Should().Equal(c[1], c[2], c[0]);
    }

    [Fact, Trait("Conformance", "GRP-018")]
    public void GRP_018_Batch_Reset_Follows_The_Add_Whose_Construct_Hook_Closes_The_Batch()
    {
        using var hub = new MessageHub();
        var (g, c) = ConstructedGroup(hub, autoConstructOnAdd: true);
        var messages = HubMessages(hub, g);
        var batch = g.BatchUpdate();
        g.Move(0, 2);
        var local = new List<NotifyCollectionChangedAction>();
        var resets = 0;
        Exception? refusal = null;
        g.CollectionChanged += (_, e) =>
        {
            local.Add(e.Action);
            if (e.Action != NotifyCollectionChangedAction.Reset) return;
            resets++;
            refusal = Attempt(() => g.Remove(c[2]));
        };
        // The construct hook of v runs inside g.Add's open transaction and closes the
        // batch there. The add publishes first; the batch Reset follows before the
        // transaction ends, and its subscriber's nested Remove is refused.
        var v = Child(hub, "v", batch.Dispose);
        g.Add(v);

        local.Should().Equal(NotifyCollectionChangedAction.Add, NotifyCollectionChangedAction.Reset);
        messages.Select(message => message.Action).Should().Equal(
            NotifyCollectionChangedAction.Add, NotifyCollectionChangedAction.Reset);
        resets.Should().Be(1);
        refusal.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("membership transaction");
        g.Snapshot().Should().Equal(c[1], c[2], c[0], v);
    }

    [Fact, Trait("Conformance", "COMP-055")]
    public void COMP_055_Batch_Reset_Raised_With_No_Transaction_Open_Refuses_A_Nested_Remove()
    {
        using var hub = new MessageHub();
        var (p, c) = ConstructedComposite(hub);
        var messages = HubMessages(hub, p);
        var batch = p.BatchUpdate();
        p.Move(0, 2);
        var resets = 0;
        Exception? refusal = null;
        p.CollectionChanged += (_, e) =>
        {
            if (e.Action != NotifyCollectionChangedAction.Reset) return;
            resets++;
            refusal = Attempt(() => p.Remove(c[2]));
        };
        // No transaction is open when the batch closes, so the Reset opens one and
        // the subscriber's nested Remove is refused before it mutates anything (ADR-0266).
        batch.Dispose();

        resets.Should().Be(1);
        refusal.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("membership transaction");
        messages.Should().ContainSingle("the hub carries only the Reset")
            .Which.Action.Should().Be(NotifyCollectionChangedAction.Reset);
        p.Snapshot().Should().Equal(c[1], c[2], c[0]);
    }

    [Fact, Trait("Conformance", "COMP-055")]
    public void COMP_055_Batch_Reset_Follows_The_Add_Whose_Construct_Hook_Closes_The_Batch()
    {
        using var hub = new MessageHub();
        var (p, c) = ConstructedComposite(hub, autoConstructOnAdd: true);
        var messages = HubMessages(hub, p);
        var batch = p.BatchUpdate();
        p.Move(0, 2);
        var local = new List<NotifyCollectionChangedAction>();
        var resets = 0;
        Exception? refusal = null;
        p.CollectionChanged += (_, e) =>
        {
            local.Add(e.Action);
            if (e.Action != NotifyCollectionChangedAction.Reset) return;
            resets++;
            refusal = Attempt(() => p.Remove(c[2]));
        };
        // The construct hook of v runs inside p.Add's open transaction and closes the
        // batch there. The add publishes first; the batch Reset follows before the
        // transaction ends, and its subscriber's nested Remove is refused.
        var v = Child(hub, "v", batch.Dispose);
        p.Add(v);

        local.Should().Equal(NotifyCollectionChangedAction.Add, NotifyCollectionChangedAction.Reset);
        messages.Select(message => message.Action).Should().Equal(
            NotifyCollectionChangedAction.Add, NotifyCollectionChangedAction.Reset);
        resets.Should().Be(1);
        refusal.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("membership transaction");
        p.Snapshot().Should().Equal(c[1], c[2], c[0], v);
    }
}
