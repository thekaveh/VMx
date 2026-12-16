// docs-snippet:start modeled-subclass
using VMx.Components;
using VMx.Services;

// docs-snippet:end modeled-subclass
using System.Reactive.Concurrency;
using VMx.Composites;
using Xunit;

namespace VMx.Tests.Integration;

// docs-snippet:start modeled-subclass
public sealed record Note(string Id, string Title);

public sealed class NoteVM : ComponentVMBaseOfM<Note>
{
    public NoteVM(Note model, IMessageHub hub, IDispatcher dispatcher)
        : base($"note-{model.Id}", model, hub, dispatcher, modeledHinter: n => n.Title) { }

    public override ViewModelType Type => ViewModelType.Component;

    public Note Model { get => ModelValue; set => ModelValue = value; }

    public void Rename(string title) => Model = Model with { Title = title };
}

// docs-snippet:end modeled-subclass

/// <summary>
/// The README §3.2 subclassing sample is a modeled subclass that a container accepts.
/// This file is also compiled into VMx.Consumer.Tests, which sees only the public
/// and protected API, so the sample is proven against that surface.
/// </summary>
public class SubclassingRecipeTests
{
    private sealed class StubDispatcher : IDispatcher
    {
        public IScheduler Foreground => ImmediateScheduler.Instance;
        public IScheduler Background => ImmediateScheduler.Instance;
    }

    [Fact]
    public void ModeledSubclass_IsAContainerChild_AndRecomputesItsHint()
    {
        using var hub = new MessageHub();
        var dispatcher = new StubDispatcher();
        var note = new NoteVM(new Note("1", "Hello"), hub, dispatcher);

        var notes = CompositeVM<NoteVM>.Builder()
            .Name("notes")
            .Services(hub, dispatcher)
            .Children(() => [note])
            .Build();
        notes.Construct();

        Assert.IsAssignableFrom<IComponentVM>(note);
        Assert.Same(note, Assert.Single(notes));
        Assert.Equal("Hello", note.ModeledHint);

        note.Rename("World");
        Assert.Equal("World", note.ModeledHint);
    }
}
