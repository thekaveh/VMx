using FluentAssertions;
using VMx.Collections;
using VMx.Forms;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Producer order at the hub sends of the forms and the collections (R9.8):
/// each send flushes its own sender first. These objects queue no
/// announcement, so the entries of other view-models keep their order.
/// </summary>
[Collection("Reactive")]
public sealed class NonVmSendFlushTests : NativeTrackingTests
{
    [Fact]
    public void Each_Hub_Send_Flushes_Its_Sender_First()
    {
        // R9.8.
        var hub = new MessageHub();
        var log = new List<(string Step, object Sender)>();
        hub.Messages.Subscribe(message => log.Add(("send", message.SenderObject)));
        var serviced = new ServicedObservableCollection<string>(hub);
        var keyed = new KeyedServicedObservableCollection<string, string>(item => item, hub);
        var map = new ObservableDictionary<string, int, string>(hub);
        var form = new FormVM<string>("a", _ => Task.CompletedTask, hub, snapshotter: model => model);
        ReactiveGraph.FlushObserver = sender => log.Add(("flush", sender));
        try
        {
            Sends(serviced, () => serviced.Add("a"));
            Sends(serviced, () => serviced.ReplaceAll(["b"]));
            Sends(keyed, () => keyed.Upsert("a"));
            Sends(map, () => map.Add("a", 1, "a1"));
            Sends(map, () => map["a", 1] = "x");
            Sends(map, () => map.Remove("a", 1));
            Sends(form, () => form.SetModel("b"));
            Sends(form, () => form.Reset("c"));
            form.SetModel("d");
            log.Clear();
            Sends(form, () => form.DenyCommand.Execute(null), count: 2);
        }
        finally
        {
            ReactiveGraph.FlushObserver = null;
        }

        void Sends(object sender, Action send, int count = 1)
        {
            send();
            log.Should().Equal(Enumerable.Repeat(new[] { ("flush", sender), ("send", sender) }, count).SelectMany(pair => pair));
            log.Clear();
        }
    }

    [Fact]
    public void A_Form_Or_Collection_Send_Keeps_The_Queue_Order_Of_Other_View_Models()
    {
        // R9.8.
        var hub = new MessageHub();
        var first = new SourceVM(hub, "first");
        var second = new SourceVM(hub, "second");
        var third = new SourceVM(hub, "third");
        var items = new ServicedObservableCollection<string>(hub);
        var form = new FormVM<string>("a", _ => Task.CompletedTask, hub, snapshotter: model => model);
        hub.OnHub(first, nameof(first.N), () =>
        {
            second.N++; // queued: a drain is active
            items.Add("a");
            third.N++;
            form.SetModel("b");
        });
        var log = new List<string>();
        hub.Messages.Subscribe(message => log.Add(
            ReferenceEquals(message.SenderObject, items) ? "items" :
            ReferenceEquals(message.SenderObject, form) ? "form" : NativeSupport.Describe(message)));

        first.N++;
        log.Should().Equal("first.N", "items", "form", "second.N", "third.N");
    }
}
