// AotHostCheck: a NativeAOT consumer of VMx (#1713). CI publishes it with
// PublishAot and runs it. The negative build (-p:AotHostCheckDefaultSnapshotter=true)
// must fail, because FormVMBuilder<TM>.Build() carries RequiresUnreferencedCode.

using VMx.Components;
using VMx.Forms;
using VMx.Lifecycle;
using VMx.Services;

var vm = ComponentVM<Note>.Builder()
    .Name("trimming-check")
    .Services(new MessageHub(), RxDispatcher.Immediate())
    .Model(new Note("first"))
    .Build();

vm.Construct();
Check(vm.Status == ConstructionStatus.Constructed, "Construct");
vm.Destruct();
Check(vm.Status == ConstructionStatus.Destructed, "Destruct");
vm.Dispose();
Check(vm.Status == ConstructionStatus.Disposed, "Dispose");

using var form = FormVM<Note>.Builder()
    .Initial(new Note("draft"))
    .Persister(_ => Task.CompletedTask)
    .Snapshotter(note => note with { })
#if DEFAULT_SNAPSHOTTER
    .Build();
#else
    .BuildWithSnapshotter();
#endif

form.SetModel(new Note("edited"));
Check(form.IsDirty, "FormVM dirty after SetModel");

Console.WriteLine("AotHostCheck: all checks passed");
return 0;

static void Check(bool ok, string step)
{
    if (ok)
    {
        return;
    }

    Console.Error.WriteLine($"AotHostCheck: {step} failed");
    Environment.Exit(1);
}

internal sealed record Note(string Text);
