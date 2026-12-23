using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Forms;
using VMx.Properties;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// State first and the publication hold of the library classes (R15.2):
/// observers on the local channel and on the hub, attached before and after the
/// computed, read it fresh, and a write by one of them is announced after the
/// library's notifications.
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodePublicationTests : NativeTrackingTests
{
    /// <summary>
    /// Attaches an observer of the object's channels before and after the
    /// computed over <paramref name="read"/>, runs <paramref name="change"/>
    /// and returns what the observers read.
    /// </summary>
    private static List<T> Seen<T>(Func<T> read, Action<Action> observe, Action change)
    {
        Watch<T>? watch = null;
        var seen = new List<T>();
        void Look()
        {
            if (watch is not null) seen.Add(watch.Value);
        }
        observe(Look);
        watch = new Watch<T>(new MessageHub(), read);
        observe(Look);
        change();
        watch.Announced.Should().HaveCount(1);
        return seen;
    }

    [Fact]
    public void Observers_Of_An_ExpandableState_Read_A_Computed_Fresh_In_Any_Order()
    {
        // R15.2.
        var state = new ExpandableState();
        Seen(() => state.IsExpanded, look => state.IsExpandedChanged.Subscribe(_ => look()), state.Expand)
            .Should().Equal(true, true);
    }

    [Fact]
    public void Observers_Of_A_DerivedProperty_Read_A_Computed_Fresh_In_Any_Order()
    {
        // R15.2.
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n);
        source.OnNext(1);
        Seen(() => property.Value, look => property.ValueChanged.Subscribe(_ => look()), () => source.OnNext(2))
            .Should().Equal(2, 2);
    }

    [Fact]
    public void Local_And_Hub_Observers_Of_A_ServicedObservableCollection_Read_A_Computed_Fresh_In_Any_Order()
    {
        // R15.2.
        var hub = new MessageHub();
        var items = new ServicedObservableCollection<string>(hub);
        Seen(() => ((IReadOnlyList<string>)items).Count, look =>
            {
                items.CollectionChanged += (_, _) => look();
                hub.Messages.Subscribe(_ => look());
            }, () => items.Add("a"))
            .Should().Equal(1, 1, 1, 1);
    }

    [Fact]
    public void A_Write_By_An_Observer_Of_A_Form_Is_Announced_After_The_Forms_Notifications()
    {
        // R15.2.
        var hub = new MessageHub();
        var form = new FormVM<string>("a", _ => Task.CompletedTask, hub, snapshotter: model => model,
            validators: new Dictionary<string, Func<string, string?>> { ["title"] = model => model.Length == 0 ? "required" : null });
        var other = new SourceVM(hub, "other");
        var log = new List<string>();
        form.ErrorsChanged.Subscribe(_ => other.N++);
        form.ErrorsChanged.Subscribe(_ => log.Add("errors"));
        form.ApproveCommand.CanExecuteChanged += (_, _) => log.Add("canExecute");
        hub.Messages.Subscribe(message => log.Add(ReferenceEquals(message.SenderObject, form) ? "form" : "other"));

        form.SetModel("");
        log.Should().Equal("errors", "canExecute", "form", "other");
    }

    [Fact]
    public void A_Value_That_Returns_To_Its_Settled_One_Inside_A_Scope_Is_Not_Announced_Also_When_It_Was_Read()
    {
        // R7.2: literal, and an observer that does this at each announcement ends.
        var hub = new MessageHub();
        var list = new ObservableList<string>();
        var count = new Watch<int>(hub, () => list.Count);
        var seen = new List<int>();
        void Undo()
        {
            using (list.BatchUpdate())
            {
                list.Add("tmp");
                seen.Add(count.Value);
                list.RemoveAt(list.Count - 1);
            }
        }

        Undo();
        count.Announced.Should().BeEmpty();
        count.PropertyChanged += (_, _) =>
        {
            if (seen.Count < 20) Undo();
        };
        list.Add("a");
        count.Announced.Should().Equal(1);
        seen.Should().Equal(1, 2);
    }
}
