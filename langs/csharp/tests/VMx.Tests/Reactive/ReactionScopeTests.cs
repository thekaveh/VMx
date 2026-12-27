using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The registration scopes and the handles of reactions (R12.10), and the setup
/// that a destruct rollback runs again (R13.2). Ports the R12.10 and R13.2 blocks
/// of the prototype's <c>fix-r2</c> file.
/// </summary>
[Collection("Reactive")]
public class ReactionScopeTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();

    [Fact]
    public void Each_Handle_Removes_Its_Reaction_For_Good_And_A_Second_Call_Does_Nothing()
    {
        // R12.10
        var vm = new HostVM(_hub);
        var effect = vm.Effect(() =>
        {
            vm.Log.Add($"effect:{vm.N}");
            return () => vm.Log.Add("cleanup");
        });
        var reaction = vm.Reaction(() => vm.N, (value, _) => vm.Log.Add($"reaction:{value}"));
        var setup = vm.WhileConstructed(() => new Teardown(() => vm.Log.Add("teardown")));
        vm.Construct();
        vm.N = 1;
        foreach (var handle in new[] { effect, reaction, setup })
        {
            handle.Dispose();
            handle.Dispose();
        }
        vm.N = 2;
        vm.Destruct();
        vm.Construct();
        vm.N = 3;
        vm.Log.Should().Equal("effect:0", "cleanup", "effect:1", "reaction:1", "cleanup", "teardown");
        vm.ReactionsForTesting.Should().BeEmpty();
        vm.ObserversOf(nameof(vm.N)).Should().Be(0);
    }

    [Fact]
    public void A_Reaction_That_A_Run_Registered_Ends_With_That_Run_And_The_Next_Start_Registers_It_Again()
    {
        // R12.10
        var vm = new HostVM(_hub);
        var inner = new List<int>();
        vm.Effect(() =>
        {
            vm.Effect(() => inner.Add(vm.N));
        });
        vm.Construct();
        vm.N = 1;
        vm.Destruct();
        vm.N = 2;
        vm.Construct();
        vm.N = 3;
        inner.Should().Equal(0, 1, 2, 3);
    }

    [Fact]
    public void A_Removal_Removes_The_Reactions_That_Its_Runs_Registered_The_Deepest_And_Last_First()
    {
        // R12.7, R12.10
        var vm = new HostVM(_hub);
        var outer = vm.Effect(() =>
        {
            vm.Effect(() => () => vm.Log.Add("first"));
            vm.Effect(() =>
            {
                vm.Effect(() => () => vm.Log.Add("second.inner"));
                return () => vm.Log.Add("second");
            });
            return () => vm.Log.Add("outer");
        });
        vm.Construct();
        vm.ReactionsForTesting.Should().HaveCount(4);
        outer.Dispose();
        vm.Log.Should().Equal("second.inner", "second", "first", "outer");
        vm.ReactionsForTesting.Should().BeEmpty();
    }

    [Fact]
    public void An_Alive_Reaction_That_A_Run_Registered_Ends_When_The_Effect_Of_That_Run_Stops()
    {
        // R12.5, R12.10: the destruct alone would not stop it.
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            vm.Reaction(() => vm.N, (value, _) => vm.Log.Add($"alive:{value}"), new() { Alive = true });
        });
        vm.Construct();
        vm.N = 1;
        vm.Destruct();
        vm.N = 2;
        vm.Log.Should().Equal("alive:1");
        vm.ReactionsForTesting.Should().ContainSingle();
    }

    [Fact]
    public void A_Reaction_Registered_In_A_Run_Of_Another_ViewModels_Effect_Does_Not_Belong_To_That_Run()
    {
        // R12.10: the scope is a run of the same view-model.
        var driver = new HostVM(_hub, "driver");
        var target = new HostVM(_hub, "target");
        target.Construct();
        driver.Effect(() =>
        {
            if (driver.N == 0) target.Effect(() => target.Log.Add($"run:{target.N}"));
        });
        driver.Construct();
        driver.N = 1;
        target.N = 1;
        target.Log.Should().Equal("run:0", "run:1");
    }

    [Fact]
    public void A_Cleanup_That_A_Run_Returns_After_It_Removed_Its_Reaction_Runs_At_Once()
    {
        // R12.3, R12.10
        var vm = new HostVM(_hub);
        IDisposable? handle = null;
        handle = vm.Effect(() =>
        {
            var n = vm.N;
            if (n == 1) handle!.Dispose();
            return () => vm.Log.Add($"cleanup:{n}");
        });
        vm.Construct();
        vm.N = 1;
        vm.N = 2;
        vm.Log.Should().Equal("cleanup:0", "cleanup:1");
        vm.ObserversOf(nameof(vm.N)).Should().Be(0);
    }

    [Fact]
    public void A_Cleanup_That_Removes_Its_Own_Effect_Before_A_Run_Drops_That_Run()
    {
        // R12.3, R12.10
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        IDisposable? handle = null;
        handle = vm.Effect(() =>
        {
            vm.Log.Add($"run:{vm.N}");
            return () =>
            {
                vm.Log.Add("cleanup");
                handle!.Dispose();
            };
        });
        vm.Construct();
        vm.N = 1;
        vm.Log.Should().Equal("run:0", "cleanup");
        reports.Errors.Should().BeEmpty();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Cleanup_Of_An_Inner_Effect_That_Removes_The_Outer_Reaction_Ends_Both(bool reaction)
    {
        // R12.10: the next run of the outer reaction first removes the inner effect, and then does not run.
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        IDisposable? outer = null;
        void Register(int value)
        {
            vm.Log.Add($"run:{value}");
            vm.Effect(() => () =>
            {
                vm.Log.Add("inner");
                outer!.Dispose();
            });
        }
        outer = reaction
            ? vm.Reaction(() => vm.N, (value, _) => Register(value), new() { Immediate = true })
            : vm.Effect(() => Register(vm.N));
        vm.Construct();
        vm.N = 1;
        vm.N = 2;
        vm.Log.Should().Equal("run:0", "inner");
        vm.ReactionsForTesting.Should().BeEmpty();
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void A_Setup_That_Removes_Its_Own_Reaction_Has_Its_Resource_Released_At_Once()
    {
        // R12.6, R12.10
        var vm = new HostVM(_hub);
        IDisposable? handle = null;
        handle = vm.WhileConstructed(() =>
        {
            handle!.Dispose();
            return new Teardown(() => vm.Log.Add("teardown"));
        });
        vm.Construct();
        vm.Log.Should().Equal("teardown");
        vm.Destruct();
        vm.Log.Should().Equal("teardown");
    }

    [Fact]
    public void A_Registration_And_A_Handle_Call_Inside_A_Computed_Throw_The_Write_Error()
    {
        // R12.10, R16.7
        var vm = new HostVM(_hub);
        var handle = vm.Effect(() => vm.Log.Add($"run:{vm.N}"));
        Action[] calls =
        [
            handle.Dispose,
            () => vm.Effect(() => { }),
            () => vm.Reaction(() => vm.N, (_, _) => { }),
            () => vm.WhileConstructed(() => null),
        ];
        foreach (var call in calls)
        {
            var reader = new Watch<int>(_hub, () =>
            {
                call();
                return 0;
            });
            reader.Invoking(watch => watch.Value).Should().Throw<ReactiveWriteException>();
        }
        vm.ReactionsForTesting.Should().ContainSingle("nothing was registered or removed");
        vm.Construct();
        vm.Log.Should().Equal("run:0");
    }

    [Fact]
    public void An_Effect_Registered_In_OnConstruct_Survives_A_Rollback_And_A_Completed_Destruct_Removes_It()
    {
        // R12.10, R13.2
        var vm = new HostVM(_hub) { WhileDestructing = ReactionSupport.Failing("destruct") };
        vm.WhileConstructing = () => vm.Effect(() => vm.Log.Add($"run:{vm.N}"));
        vm.Construct();
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("destruct");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.Log.Take().Should().Equal("run:0", "run:0");
        vm.N = 1;
        vm.Log.Take().Should().Equal("run:1");

        vm.WhileDestructing = null;
        vm.Destruct();
        vm.ReactionsForTesting.Should().BeEmpty();
        vm.Construct();
        vm.Log.Take().Should().Equal("run:1");
        vm.N = 2;
        vm.Log.Should().Equal("run:2");
    }

    [Fact]
    public void A_Rolled_Back_Construct_Removes_The_Reactions_That_Its_Hook_Registered()
    {
        // R12.10: the rollback publishes Destructed too.
        var vm = new HostVM(_hub);
        vm.WhileConstructing = () =>
        {
            vm.Effect(() => vm.Log.Add("run"));
            throw new InvalidOperationException("construct");
        };
        vm.Invoking(host => host.Construct()).Should().Throw<InvalidOperationException>().WithMessage("construct");
        vm.ReactionsForTesting.Should().BeEmpty();
        vm.Log.Should().BeEmpty();
    }

    [Fact]
    public void An_Alive_Reaction_Registered_In_OnConstruct_Outlives_The_Construct()
    {
        // R12.5, R12.10: an alive reaction is never construct-scoped.
        var vm = new HostVM(_hub);
        var registered = false;
        vm.WhileConstructing = () =>
        {
            if (registered) return;
            registered = true;
            vm.Reaction(() => vm.N, (value, _) => vm.Log.Add($"alive:{value}"), new() { Alive = true });
        };
        vm.Construct();
        vm.Destruct();
        vm.N = 1;
        vm.Log.Should().Equal("alive:1");
    }

    [Fact]
    public void A_Setup_That_The_Destruct_Tore_Down_Runs_Again_After_The_Rollback()
    {
        // R12.6, R13.2
        var vm = new HostVM(_hub) { WhileDestructing = ReactionSupport.Failing("destruct") };
        vm.WhileConstructed(() =>
        {
            vm.Log.Add("setup");
            return new Teardown(() => vm.Log.Add("teardown"));
        });
        vm.Construct();
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>();
        vm.Log.Should().Equal("setup", "teardown", "setup");
    }

    [Fact]
    public void A_Handle_That_A_Caller_Keeps_Does_Not_Keep_A_Disposed_ViewModel_Alive()
    {
        // R17.2
        var (handle, vm) = Register();
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        vm.IsAlive.Should().BeFalse();
        handle.Dispose();

        [MethodImpl(MethodImplOptions.NoInlining)]
        (IDisposable Handle, WeakReference ViewModel) Register()
        {
            var host = new HostVM(_hub);
            var registered = host.Effect(() => host.Log.Add($"{host.N}"));
            host.Construct();
            host.Dispose();
            return (registered, new WeakReference(host));
        }
    }
}
