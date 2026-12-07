using VMx.Builders;
using VMx.Components;
using VMx.Forms;
using VMx.Lifecycle;
using VMx.Services;
using Xunit;

namespace VMx.Trimming.Tests;

/// <summary>
/// The lifecycle and form paths a trimmed or NativeAOT app runs. This project sets
/// JsonSerializerIsReflectionEnabledByDefault=false, so a reflection-based JSON call
/// fails these tests (#1713).
/// </summary>
public class ReflectionDisabledLifecycleTests
{
    private sealed record Note(string Text);

    [Fact]
    public void ComponentConstructDestructDispose_RunsWithoutReflectionBasedJson()
    {
        var vm = ComponentVM<Note>.Builder()
            .Name("trimming-check")
            .Services(new MessageHub(), RxDispatcher.Immediate())
            .Model(new Note("first"))
            .Build();

        vm.Construct();
        Assert.Equal(ConstructionStatus.Constructed, vm.Status);

        vm.Destruct();
        Assert.Equal(ConstructionStatus.Destructed, vm.Status);

        vm.Dispose();
        Assert.Equal(ConstructionStatus.Disposed, vm.Status);
    }

    [Fact]
    public void FormBuildWithSnapshotter_TracksDirtyWithoutReflectionBasedJson()
    {
        var form = FormVM<Note>.Builder()
            .Initial(new Note("draft"))
            .Persister(_ => Task.CompletedTask)
            .Snapshotter(note => note with { })
            .BuildWithSnapshotter();

        form.SetModel(new Note("edited"));

        Assert.True(form.IsDirty);
    }

    [Fact]
    public void FormBuildWithSnapshotter_WithoutSnapshotter_ThrowsBuilderValidationException()
    {
        var builder = FormVM<Note>.Builder()
            .Initial(new Note("draft"))
            .Persister(_ => Task.CompletedTask);

        var ex = Assert.Throws<BuilderValidationException>(() => builder.BuildWithSnapshotter());

        Assert.Contains("Snapshotter", ex.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void FormBuild_WithoutSnapshotter_ThrowsBecauseTheDefaultSnapshotterNeedsReflection()
    {
        var builder = FormVM<Note>.Builder()
            .Initial(new Note("draft"))
            .Persister(_ => Task.CompletedTask);

        Assert.Throws<InvalidOperationException>(() => builder.Build());
    }
}
