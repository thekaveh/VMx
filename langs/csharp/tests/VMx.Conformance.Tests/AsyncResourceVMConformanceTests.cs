using System.ComponentModel;
using System.Reactive.Linq;
using System.Reflection;
using FluentAssertions;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

public sealed class AsyncResourceVMConformanceTests
{
    [Fact, Trait("Conformance", "ARES-001")]
    public void ARES_001_Initial_State_And_Commands()
    {
        using var hub = new MessageHub();
        var stateNotifications = new List<string>();
        using var subscription = hub.Messages
            .OfType<IPropertyChangedMessage<IComponentVM>>()
            .Where(message => message.PropertyName == nameof(AsyncResourceVM<int>.State))
            .Subscribe(message => stateNotifications.Add(message.PropertyName));
        var calls = 0;
        var vm = Create(hub, _ => { calls++; return Task.FromResult(1); });

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.HasValue.Should().BeFalse();
        vm.State.Error.Should().BeNull();
        calls.Should().Be(0);
        stateNotifications.Should().BeEmpty();
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-001")]
    public void ARES_001_Construction_Hint()
    {
        using var hub = new MessageHub();
        var plain = new AsyncResourceVM<int>("plain", _ => Task.FromResult(1), hub, new TestDispatcher());
        var hinted = new AsyncResourceVM<int>(
            "hinted", _ => Task.FromResult(1), hub, new TestDispatcher(), hint: "Orders");

        plain.Hint.Should().Be("");
        hinted.Hint.Should().Be("Orders");
    }

    [Fact, Trait("Conformance", "ARES-002")]
    public async Task ARES_002_Success_Publishes_Ordinary_State_Pairs()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var vm = Create(hub, _ => result.Task);
        var local = new List<string?>();
        var shared = new List<string>();
        vm.PropertyChanged += (_, e) => local.Add(e.PropertyName);
        using var subscription = hub.Messages
            .OfType<IPropertyChangedMessage<IComponentVM>>()
            .Where(message => ReferenceEquals(message.SenderObject, vm))
            .Subscribe(message => shared.Add(message.PropertyName));

        var load = vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        result.SetResult(42);
        await load;

        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        local.Should().Equal(nameof(vm.State), nameof(vm.State));
        shared.Should().Equal(local!);
        vm.LoadCommand.CanExecute(null).Should().BeFalse();
        vm.ReloadCommand.CanExecute(null).Should().BeTrue();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact]
    public async Task Start_Notification_Failure_Runs_The_Loader_And_Completes_The_Load()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(42);
        });
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
            throw new InvalidOperationException("observer");

        Func<Task> act = () => vm.LoadAsync();

        await act.Should().ThrowAsync<InvalidOperationException>()
            .WithMessage("observer");
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        calls.Should().Be(1);
        vm.LoadCommand.CanExecute(null).Should().BeFalse();
        vm.ReloadCommand.CanExecute(null).Should().BeTrue();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact]
    public async Task Awaited_Command_Start_Notification_Failure_Does_Not_Cancel_The_Load()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(42);
        });
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Loading)
                throw new InvalidOperationException("start observer");
        };

        Func<Task> act = () => vm.LoadCommand.ExecuteAsync();

        await act.Should().NotThrowAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        calls.Should().Be(1);
    }

    [Fact]
    public async Task Fire_And_Forget_Start_Notification_Failure_Does_Not_Cancel_The_Load()
    {
        using var hub = new MessageHub();
        var ready = NewSource<int>();
        var vm = Create(hub, _ => Task.FromResult(42));
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Loading)
                throw new InvalidOperationException("start observer");
        };
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State) && vm.State.Status == AsyncResourceStatus.Ready)
                ready.TrySetResult(vm.State.Value);
        };

        vm.LoadCommand.Execute(null);
        var value = await ready.Task.WaitAsync(HangGuard);

        value.Should().Be(42);
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
    }

    [Fact]
    public async Task Completion_Notification_Failure_Keeps_Ready_Disposes_And_Notifies_All()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var vm = Create(hub, _ => result.Task);
        var reloadNotifications = 0;
        var cancelNotifications = 0;
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Ready)
                throw new InvalidOperationException("completion observer");
        };
        vm.ReloadCommand.CanExecuteChanged += (_, _) => reloadNotifications++;
        vm.CancelCommand.CanExecuteChanged += (_, _) => cancelNotifications++;

        var load = vm.LoadAsync();
        var cancellation = CurrentCancellation(vm);
        result.SetResult(42);
        Func<Task> act = async () => await load;

        await act.Should().ThrowAsync<InvalidOperationException>()
            .WithMessage("completion observer");
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        reloadNotifications.Should().Be(2);
        cancelNotifications.Should().Be(2);
        Action accessDisposedSource = () => _ = cancellation.Token;
        accessDisposedSource.Should().Throw<ObjectDisposedException>();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Command_Routes_Completion_Notification_Failure_With_Ready_State(
        bool fireAndForget)
    {
        using var hub = new MessageHub();
        var observed = NewSource<Exception>();
        var vm = Create(hub, _ => Task.FromResult(42));
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Ready)
                throw new InvalidOperationException("completion observer");
        };
        using var subscription = vm.LoadCommand.Errors.Subscribe(observed.SetResult);

        if (fireAndForget)
        {
            vm.LoadCommand.Execute(null);
            var error = await observed.Task.WaitAsync(HangGuard);
            error.Should().BeOfType<InvalidOperationException>()
                .Which.Message.Should().Be("completion observer");
        }
        else
        {
            Func<Task> act = () => vm.LoadCommand.ExecuteAsync();
            await act.Should().ThrowAsync<InvalidOperationException>()
                .WithMessage("completion observer");
            observed.Task.IsCompleted.Should().BeFalse();
        }

        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
    }

    [Fact]
    public async Task Failure_Notification_Exception_Still_Disposes_Operation()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var vm = Create(hub, _ => result.Task);
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Error)
                throw new InvalidOperationException("failure observer");
        };

        var load = vm.LoadAsync();
        var cancellation = CurrentCancellation(vm);
        result.SetException(new ArgumentException("loader"));
        Func<Task> act = async () => await load;

        await act.Should().ThrowAsync<InvalidOperationException>()
            .WithMessage("failure observer");
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.Error.Should().BeOfType<ArgumentException>();
        Action accessDisposedSource = () => _ = cancellation.Token;
        accessDisposedSource.Should().Throw<ObjectDisposedException>();
    }

    [Fact]
    public async Task Superseding_Start_Rolls_Back_When_Previous_Cancellation_Callback_Throws()
    {
        using var hub = new MessageHub();
        var first = NewSource<int>();
        var cleaned = new List<int>();
        var calls = 0;
        var vm = Create(
            hub,
            token =>
            {
                calls++;
                token.Register(() => throw new InvalidOperationException("cancel callback"));
                return first.Task;
            },
            cleanup: cleaned.Add);
        var older = vm.LoadAsync();

        Func<Task> act = () => vm.ReloadAsync();

        var thrown = await act.Should().ThrowAsync<AggregateException>();
        thrown.Which.InnerExceptions.Should().ContainSingle()
            .Which.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("cancel callback");
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        calls.Should().Be(1);
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();

        first.SetResult(42);
        await WaitUntilAsync(() => cleaned.Count == 1);
        await older;
        cleaned.Should().Equal(42);
    }

    [Fact, Trait("Conformance", "ARES-003")]
    public async Task ARES_003_Failure_Is_State_Not_Command_Error()
    {
        using var hub = new MessageHub();
        var failure = new InvalidOperationException("offline");
        var vm = Create(hub, _ => Task.FromException<int>(failure));
        var commandErrors = new List<Exception>();
        using var subscription = vm.LoadCommand.Errors.Subscribe(commandErrors.Add);

        vm.LoadCommand.Execute(null);
        await WaitUntilAsync(() => vm.State.Status == AsyncResourceStatus.Error);

        vm.State.Error.Should().BeSameAs(failure);
        vm.State.HasValue.Should().BeFalse();
        commandErrors.Should().BeEmpty();
        vm.ReloadCommand.CanExecute(null).Should().BeTrue();
    }

    [Fact, Trait("Conformance", "ARES-004")]
    public async Task ARES_004_Retry_Replaces_Error_With_Ready()
    {
        using var hub = new MessageHub();
        var second = NewSource<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1
            ? Task.FromException<int>(new InvalidOperationException("first"))
            : second.Task);

        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        var reload = vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.State.HasValue.Should().BeFalse();
        vm.State.Error.Should().BeNull();
        second.SetResult(7);
        await reload;
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(7);
        vm.State.Error.Should().BeNull();
    }

    [Fact, Trait("Conformance", "ARES-005")]
    public async Task ARES_005_Cancel_Initial_Load_Restores_Idle()
    {
        using var hub = new MessageHub();
        var observedCancellation = NewSource();
        var vm = Create(hub, async token =>
        {
            try
            {
                await Task.Delay(Timeout.Infinite, token);
                return 0;
            }
            catch (OperationCanceledException)
            {
                observedCancellation.TrySetResult();
                throw;
            }
        });

        var load = vm.LoadAsync();
        vm.CancelCommand.Execute(null);
        await load;
        await observedCancellation.Task;

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.Error.Should().BeNull();
        vm.Cancel();
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);

        using var alreadyCancelled = new CancellationTokenSource();
        alreadyCancelled.Cancel();
        var invoked = false;
        var preCancelled = Create(hub, _ =>
        {
            invoked = true;
            return Task.FromResult(1);
        });
        await preCancelled.LoadAsync(alreadyCancelled.Token);
        invoked.Should().BeFalse();
        preCancelled.State.Status.Should().Be(AsyncResourceStatus.Idle);
    }

    [Fact, Trait("Conformance", "ARES-005")]
    public async Task ARES_005_Cancel_Command_Load_Emits_No_Command_Error()
    {
        using var hub = new MessageHub();
        var started = NewSource();
        var observedCancellation = NewSource();
        var vm = Create(hub, async token =>
        {
            started.TrySetResult();
            try
            {
                await Task.Delay(Timeout.Infinite, token);
                return 0;
            }
            catch (OperationCanceledException)
            {
                observedCancellation.TrySetResult();
                throw;
            }
        });
        var commandErrors = new List<Exception>();
        using var subscription = vm.LoadCommand.Errors.Subscribe(commandErrors.Add);

        vm.LoadCommand.Execute(null);
        await started.Task.WaitAsync(HangGuard);
        vm.CancelCommand.Execute(null);
        await observedCancellation.Task.WaitAsync(HangGuard);
        await WaitUntilAsync(() => !vm.LoadCommand.IsExecuting);

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.Error.Should().BeNull();
        commandErrors.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "ARES-006")]
    public async Task ARES_006_Retains_Previous_Through_Cancel_And_Failure()
    {
        using var hub = new MessageHub();
        var second = NewSource<int>();
        var failure = new InvalidOperationException("refresh");
        var attempt = 0;
        var cleaned = new List<int>();
        var vm = Create(hub, _ => ++attempt switch
        {
            1 => Task.FromResult(3),
            2 => second.Task,
            _ => Task.FromException<int>(failure),
        }, AsyncResourceRetention.RetainPrevious, cleaned.Add);

        await vm.LoadAsync();
        var reload = vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.State.Value.Should().Be(3);
        vm.Cancel();
        await reload;
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(3);
        cleaned.Should().BeEmpty();

        await vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.Value.Should().Be(3);
        vm.State.Error.Should().BeSameAs(failure);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Public_Cancel_Suppresses_Rollback_Observer_Failure(bool useCommand)
    {
        using var hub = new MessageHub();
        var started = NewSource();
        var result = NewSource<int>();
        var cancellationCallbackEntered = NewSource();
        var releaseCancellationCallback = NewSource();
        var cleaned = new List<int>();
        var rollbackFailures = 0;
        var vm = Create(hub, token =>
        {
            started.TrySetResult();
            token.Register(() =>
            {
                result.TrySetResult(42);
                cancellationCallbackEntered.TrySetResult();
                releaseCancellationCallback.Task.GetAwaiter().GetResult();
            });
            return result.Task;
        }, cleanup: cleaned.Add);
        vm.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.State.Status == AsyncResourceStatus.Idle && rollbackFailures == 0)
            {
                rollbackFailures = 1;
                throw new InvalidOperationException("cancel rollback observer");
            }
        };
        var load = vm.LoadAsync();
        await started.Task;

        var cancel = () =>
        {
            if (useCommand) vm.CancelCommand.Execute(null);
            else vm.Cancel();
        };
        var cancellation = Task.Run(cancel);
        await cancellationCallbackEntered.Task;
        try
        {
            await WaitUntilAsync(() => vm.State.Status != AsyncResourceStatus.Loading);
            vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        }
        finally
        {
            releaseCancellationCallback.TrySetResult();
        }
        await cancellation;
        await load;
        await WaitUntilAsync(() => cleaned.Count == 1);

        cleaned.Should().Equal(42);
        rollbackFailures.Should().Be(1);
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact]
    public async Task External_Cancellation_Invalidates_Before_Loader_Callback_Completes()
    {
        using var hub = new MessageHub();
        using var cancellationSource = new CancellationTokenSource();
        var cancellationCallbackEntered = NewSource();
        var releaseCancellationCallback = NewSource();
        var result = NewSource<int>();
        var cleaned = new List<int>();
        var vm = Create(hub, token =>
        {
            token.Register(() =>
            {
                result.TrySetResult(42);
                cancellationCallbackEntered.TrySetResult();
                releaseCancellationCallback.Task.GetAwaiter().GetResult();
            });
            return result.Task;
        }, cleanup: cleaned.Add);
        var load = vm.LoadAsync(cancellationSource.Token);

        var cancellation = Task.Run(cancellationSource.Cancel);
        await cancellationCallbackEntered.Task;
        try
        {
            await WaitUntilAsync(() => vm.State.Status != AsyncResourceStatus.Loading);
            vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        }
        finally
        {
            releaseCancellationCallback.TrySetResult();
        }
        await cancellation;
        await load;
        await WaitUntilAsync(() => cleaned.Count == 1);

        cleaned.Should().Equal(42);
    }

    [Fact, Trait("Conformance", "ARES-007")]
    public async Task ARES_007_Discard_Cleans_Before_Loading()
    {
        using var hub = new MessageHub();
        var second = NewSource<int>();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt switch
        {
            1 => Task.FromResult(5),
            2 => second.Task,
            _ => Task.FromException<int>(new InvalidOperationException("offline")),
        }, cleanup: cleaned.Add);

        await vm.LoadAsync();
        var cleanedWhenLoading = new List<int>();
        var loadingNotifications = 0;
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName != nameof(vm.State) || vm.State.Status != AsyncResourceStatus.Loading)
                return;
            loadingNotifications++;
            cleanedWhenLoading = cleaned.ToList();
        };
        var reload = vm.ReloadAsync();
        loadingNotifications.Should().Be(1);
        cleanedWhenLoading.Should().Equal(5);
        cleaned.Should().Equal(5);
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.State.HasValue.Should().BeFalse();
        vm.Cancel();
        await reload;
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.HasValue.Should().BeFalse();
    }

    [Fact]
    public async Task DiscardCleanupThatStartsNewReloadSuppressesSupersededNotification()
    {
        using var hub = new MessageHub();
        AsyncResourceVM<int>? vm = null;
        Task reentrantReload = Task.CompletedTask;
        var reentered = false;
        var nextValue = 0;
        var changes = new List<string?>();
        vm = Create(hub, _ => Task.FromResult(++nextValue), cleanup: value =>
        {
            if (value == 1 && !reentered)
            {
                reentered = true;
                reentrantReload = vm!.ReloadAsync();
            }
        });
        vm.PropertyChanged += (_, e) => changes.Add(e.PropertyName);

        await vm.LoadAsync();
        changes.Clear();
        await vm.ReloadAsync();
        await reentrantReload;

        changes.Should().Equal(nameof(vm.State), nameof(vm.State));
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(2);
        nextValue.Should().Be(2);
    }

    [Fact]
    public async Task ReplacementCleanupThatStartsNewReloadSuppressesSupersededNotification()
    {
        using var hub = new MessageHub();
        AsyncResourceVM<int>? vm = null;
        Task reentrantReload = Task.CompletedTask;
        var reentered = false;
        var nextValue = 0;
        var changes = new List<string?>();
        vm = Create(
            hub,
            _ => Task.FromResult(++nextValue),
            AsyncResourceRetention.RetainPrevious,
            value =>
            {
                if (value == 1 && !reentered)
                {
                    reentered = true;
                    reentrantReload = vm!.ReloadAsync();
                }
            });
        vm.PropertyChanged += (_, e) => changes.Add(e.PropertyName);

        await vm.LoadAsync();
        changes.Clear();
        await vm.ReloadAsync();
        await reentrantReload;

        changes.Should().Equal(nameof(vm.State), nameof(vm.State), nameof(vm.State));
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(3);
        nextValue.Should().Be(3);
    }

    [Fact, Trait("Conformance", "ARES-008")]
    public async Task ARES_008_Latest_Start_Wins()
    {
        using var hub = new MessageHub();
        // `first` runs continuations synchronously, so the library's late-result
        // continuation (ExecuteSynchronously) has finished by the time both
        // `first.SetResult` and `await older` return: no race with the count.
        var first = new TaskCompletionSource<int>();
        var second = NewSource<int>();
        var tokens = new List<CancellationToken>();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, token =>
        {
            tokens.Add(token);
            return ++attempt == 1 ? first.Task : second.Task;
        }, cleanup: cleaned.Add);

        var notifications = new List<string>();
        vm.PropertyChanged += (_, e) => notifications.Add($"property:{e.PropertyName}");
        vm.LoadCommand.CanExecuteChanged += (_, _) => notifications.Add("command:load");
        vm.ReloadCommand.CanExecuteChanged += (_, _) => notifications.Add("command:reload");
        vm.CancelCommand.CanExecuteChanged += (_, _) => notifications.Add("command:cancel");

        var older = vm.LoadAsync();
        var newer = vm.ReloadAsync();
        tokens.Should().HaveCount(2);
        tokens[0].IsCancellationRequested.Should().BeTrue("the older loader receives cancellation");
        tokens[1].IsCancellationRequested.Should().BeFalse();
        var beforeOlderSettles = notifications.Count;
        first.SetResult(1);
        await older;
        cleaned.Should().Equal([1], "the late continuation has run and cleaned the stale value");
        notifications.Should().HaveCount(beforeOlderSettles,
            "the older completion causes no state or command notification");
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        second.SetResult(2);
        await newer;
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(2);
    }

    [Fact, Trait("Conformance", "ARES-008")]
    public async Task ARES_008_Older_Failure_After_Newer_Success_Is_Silent()
    {
        using var hub = new MessageHub();
        var first = NewSource<int>();
        var second = NewSource<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1 ? first.Task : second.Task);
        var notifications = new List<string>();
        vm.PropertyChanged += (_, e) => notifications.Add($"property:{e.PropertyName}");
        vm.LoadCommand.CanExecuteChanged += (_, _) => notifications.Add("command:load");
        vm.ReloadCommand.CanExecuteChanged += (_, _) => notifications.Add("command:reload");
        vm.CancelCommand.CanExecuteChanged += (_, _) => notifications.Add("command:cancel");

        var older = vm.LoadAsync();
        var newer = vm.ReloadAsync();
        second.SetResult(2);
        await newer;
        var afterNewer = notifications.Count;
        first.SetException(new InvalidOperationException("stale failure"));
        await Record.ExceptionAsync(() => older);

        notifications.Should().HaveCount(afterNewer,
            "the older failure causes no state or command notification");
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(2);
        vm.State.Error.Should().BeNull("only the newer outcome determines the final state");
    }

    [Fact, Trait("Conformance", "ARES-009")]
    public async Task ARES_009_Stale_Success_Cleans_Without_Notification()
    {
        using var hub = new MessageHub();
        var first = NewSource<int>();
        var second = NewSource<int>();
        var cleaned = new List<int>();
        var changes = new List<PropertyChangedEventArgs>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1 ? first.Task : second.Task, cleanup: cleaned.Add);
        vm.PropertyChanged += (_, e) => changes.Add(e);

        var older = vm.LoadAsync();
        var newer = vm.ReloadAsync();
        second.SetResult(2);
        await newer;
        var count = changes.Count;
        first.SetResult(1);
        await WaitUntilAsync(() => cleaned.Count == 1);

        cleaned.Should().Equal(1);
        changes.Should().HaveCount(count);
        vm.State.Value.Should().Be(2);
        await older;
    }

    [Fact, Trait("Conformance", "ARES-010")]
    public async Task ARES_010_Replacement_And_Disposal_Cleanup_Once()
    {
        using var hub = new MessageHub();
        var value = 0;
        var cleaned = new List<int>();
        var vm = Create(hub, _ => Task.FromResult(++value),
            AsyncResourceRetention.RetainPrevious, cleaned.Add);

        await vm.LoadAsync();
        await vm.ReloadAsync();
        cleaned.Should().Equal(1);
        vm.Dispose();
        vm.Dispose();
        cleaned.Should().Equal(1, 2);
    }

    private sealed class DisposableValue : IDisposable
    {
        public int DisposeCalls;
        public void Dispose() => DisposeCalls++;
    }

    [Fact, Trait("Conformance", "ARES-010")]
    public async Task ARES_010_Without_Cleanup_No_Value_Is_Disposed()
    {
        using var hub = new MessageHub();
        var values = new List<DisposableValue>();
        var vm = new AsyncResourceVM<DisposableValue>(
            "resource",
            _ =>
            {
                var value = new DisposableValue();
                values.Add(value);
                return Task.FromResult(value);
            },
            hub,
            new TestDispatcher(),
            retention: AsyncResourceRetention.RetainPrevious);

        await vm.LoadAsync();
        await vm.ReloadAsync();
        vm.Dispose();
        vm.Dispose();

        values.Should().HaveCount(2);
        values.Should().OnlyContain(value => value.DisposeCalls == 0,
            "without cleanup no value is reflectively or implicitly disposed");
    }

    [Fact, Trait("Conformance", "ARES-010")]
    public async Task ARES_010_Disposal_Cleans_Accepted_Value_When_Command_Observer_Throws()
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var vm = Create(hub, _ => Task.FromResult(7), cleanup: cleaned.Add);
        await vm.LoadAsync();
        vm.CancelCommand.CanExecuteChanged += (_, _) =>
            throw new InvalidOperationException("terminal observer");

        Action dispose = vm.Dispose;

        dispose.Should().Throw<InvalidOperationException>().WithMessage("terminal observer");
        cleaned.Should().ContainSingle("accepted values require cleanup even when observers fail")
            .Which.Should().Be(7);
    }

    [Fact, Trait("Conformance", "ARES-011")]
    public async Task ARES_011_Disposal_Cancels_And_Late_Completion_Is_Inert()
    {
        using var hub = new MessageHub();
        var late = NewSource<int>();
        var cleaned = new List<int>();
        var changes = 0;
        var calls = 0;
        CancellationToken token = default;
        var vm = Create(hub, currentToken =>
        {
            calls++;
            token = currentToken;
            return late.Task;
        }, cleanup: cleaned.Add);
        vm.PropertyChanged += (_, _) => changes++;

        var load = vm.LoadAsync();
        vm.Dispose();
        vm.Dispose();
        var count = changes;
        token.IsCancellationRequested.Should().BeTrue();
        vm.LoadCommand.CanExecute(null).Should().BeFalse();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
        late.SetResult(9);
        await WaitUntilAsync(() => cleaned.Count == 1);
        await vm.LoadAsync();
        await vm.ReloadAsync();
        vm.Cancel();

        cleaned.Should().Equal(9);
        changes.Should().Be(count);
        calls.Should().Be(1);
        await load;
    }

    [Fact, Trait("Conformance", "ARES-011")]
    public async Task ARES_011_Load_From_A_Disposed_Observer_Starts_No_Loader()
    {
        using var hub = new MessageHub();
        var calls = 0;
        Task? late = null;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        });
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == "Status" && vm.Status == ConstructionStatus.Disposed)
                late ??= vm.LoadAsync();
        };

        vm.Dispose();
        if (late is not null) await late;

        calls.Should().Be(0);
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
    }

    [Fact, Trait("Conformance", "ARES-012")]
    public async Task ARES_012_Loader_Self_Cancellation_Restores_Idle_On_Initial_Load()
    {
        using var hub = new MessageHub();
        using var foreign = new CancellationTokenSource();
        var gate = NewSource();
        var vm = Create(hub, async _ =>
        {
            await gate.Task;
            foreign.Cancel();
            throw new OperationCanceledException(foreign.Token);
        });
        var commandErrors = new List<Exception>();
        using var subscription = vm.LoadCommand.Errors.Subscribe(commandErrors.Add);

        var load = vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        gate.SetResult();
        await load;

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.HasValue.Should().BeFalse();
        vm.State.Error.Should().BeNull();
        commandErrors.Should().BeEmpty();
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-012")]
    public async Task ARES_012_Loader_Self_Cancellation_Through_Load_Command_Emits_No_Error()
    {
        using var hub = new MessageHub();
        var vm = Create(hub, _ => Task.FromCanceled<int>(new CancellationToken(true)));
        var commandErrors = new List<Exception>();
        var changes = new List<AsyncResourceStatus>();
        using var subscription = vm.LoadCommand.Errors.Subscribe(commandErrors.Add);
        vm.PropertyChanged += (_, _) => changes.Add(vm.State.Status);

        vm.LoadCommand.Execute(null);
        await WaitUntilAsync(() => changes.Count == 2);

        changes.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Idle);
        vm.State.Error.Should().BeNull();
        commandErrors.Should().BeEmpty();
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-012")]
    public async Task ARES_012_Loader_Self_Cancellation_On_Discard_Reload_Restores_Idle()
    {
        using var hub = new MessageHub();
        using var foreign = new CancellationTokenSource();
        foreign.Cancel();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1
            ? Task.FromResult(5)
            : Task.FromException<int>(new OperationCanceledException(foreign.Token)),
            cleanup: cleaned.Add);
        var commandErrors = new List<Exception>();
        using var subscription = vm.ReloadCommand.Errors.Subscribe(commandErrors.Add);

        await vm.LoadAsync();
        await vm.ReloadAsync();

        cleaned.Should().Equal(5);
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.HasValue.Should().BeFalse();
        vm.State.Error.Should().BeNull();
        commandErrors.Should().BeEmpty();
        vm.LoadCommand.CanExecute(null).Should().BeTrue();
        vm.ReloadCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-012")]
    public async Task ARES_012_Loader_Self_Cancellation_On_Retained_Reload_Restores_Ready()
    {
        using var hub = new MessageHub();
        using var foreign = new CancellationTokenSource();
        foreign.Cancel();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1
            ? Task.FromResult(5)
            : Task.FromException<int>(new OperationCanceledException(foreign.Token)),
            AsyncResourceRetention.RetainPrevious, cleaned.Add);
        var commandErrors = new List<Exception>();
        using var subscription = vm.ReloadCommand.Errors.Subscribe(commandErrors.Add);

        await vm.LoadAsync();
        vm.ReloadCommand.Execute(null);
        await WaitUntilAsync(() => vm.State.Status != AsyncResourceStatus.Loading);

        cleaned.Should().BeEmpty();
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(5);
        vm.State.Error.Should().BeNull();
        commandErrors.Should().BeEmpty();
        vm.LoadCommand.CanExecute(null).Should().BeFalse();
        vm.ReloadCommand.CanExecute(null).Should().BeTrue();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-012")]
    public async Task ARES_012_Superseded_Loader_Cancellation_Is_Stale()
    {
        using var hub = new MessageHub();
        using var foreign = new CancellationTokenSource();
        var firstGate = NewSource();
        var second = NewSource<int>();
        var attempt = 0;
        Task<int>? older = null;
        async Task<int> OlderLoader()
        {
            await firstGate.Task;
            foreign.Cancel();
            throw new OperationCanceledException(foreign.Token);
        }
        var vm = Create(hub, _ => ++attempt == 2 ? second.Task : older = OlderLoader());

        var load = vm.LoadAsync();
        var reload = vm.ReloadAsync();
        await load;
        var notifications = 0;
        vm.PropertyChanged += (_, _) => notifications++;
        vm.LoadCommand.CanExecuteChanged += (_, _) => notifications++;
        vm.ReloadCommand.CanExecuteChanged += (_, _) => notifications++;
        vm.CancelCommand.CanExecuteChanged += (_, _) => notifications++;
        var commandErrors = new List<Exception>();
        using var loadErrors = vm.LoadCommand.Errors.Subscribe(commandErrors.Add);
        using var reloadErrors = vm.ReloadCommand.Errors.Subscribe(commandErrors.Add);
        firstGate.SetResult();
        // The VM observes the older loader's completion synchronously, before
        // this await resumes.
        var olderCompletion = () => older!;
        await olderCompletion.Should().ThrowAsync<OperationCanceledException>();

        notifications.Should().Be(0);
        commandErrors.Should().BeEmpty();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.CancelCommand.CanExecute(null).Should().BeTrue();
        second.SetResult(8);
        await reload;
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(8);
    }

    private static AsyncResourceVM<int> Create(
        IMessageHub hub,
        Func<CancellationToken, Task<int>> loader,
        AsyncResourceRetention retention = AsyncResourceRetention.DiscardPrevious,
        Action<int>? cleanup = null) =>
        new("resource", loader, hub, new TestDispatcher(), retention: retention,
            cleanupValue: cleanup);

    private static TaskCompletionSource<T> NewSource<T>() =>
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    private static TaskCompletionSource NewSource() =>
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    private static CancellationTokenSource CurrentCancellation(AsyncResourceVM<int> vm)
    {
        var operation = typeof(AsyncResourceVM<int>)
            .GetField("_operation", BindingFlags.Instance | BindingFlags.NonPublic)!
            .GetValue(vm)!;
        return (CancellationTokenSource)operation.GetType()
            .GetProperty("Cancellation", BindingFlags.Instance | BindingFlags.Public)!
            .GetValue(operation)!;
    }

    private static async Task WaitUntilAsync(Func<bool> predicate)
    {
        for (var i = 0; i < 1000 && !predicate(); i++)
            await Task.Delay(1);
        predicate().Should().BeTrue("the asynchronous condition should settle");
    }

    [Fact, Trait("Conformance", "ARES-013")]
    public async Task ARES_013_Cancelled_Discard_Retry_From_Error_Restores_Error()
    {
        using var hub = new MessageHub();
        var second = NewSource<int>();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt switch
        {
            1 => Task.FromException<int>(new InvalidOperationException("offline")),
            _ => second.Task,
        }, cleanup: cleaned.Add);
        var published = new List<AsyncResourceState<int>>();
        var commandErrors = new List<Exception>();

        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State)) published.Add(vm.State);
        };
        using var subscription = vm.ReloadCommand.Errors.Subscribe(commandErrors.Add);

        vm.ReloadCommand.Execute(null);
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.Cancel();
        await WaitUntilAsync(() => !vm.ReloadCommand.IsExecuting);
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.HasValue.Should().BeFalse();
        cleaned.Should().BeEmpty();
        published.Should().NotBeEmpty();
        published.Select(state => state.Status).Should().NotContain(AsyncResourceStatus.Idle);
        published[^1].Status.Should().Be(AsyncResourceStatus.Error);
        published[^1].HasValue.Should().BeFalse();
        commandErrors.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "ARES-014")]
    public async Task ARES_014_Refresh_From_Idle_Loads_Once()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return result.Task;
        });
        var statuses = RecordStatuses(vm);

        var refresh = vm.RefreshAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        calls.Should().Be(1);
        result.SetResult(42);
        await refresh;

        calls.Should().Be(1);
        statuses.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-014")]
    public async Task ARES_014_Refresh_From_Ready_And_Error_Reloads_Once_Each()
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt switch
        {
            1 => Task.FromResult(1),
            2 => Task.FromException<int>(new InvalidOperationException("offline")),
            _ => Task.FromResult(3),
        }, cleanup: cleaned.Add);
        await vm.LoadAsync();
        vm.State.Value.Should().Be(1);
        var statuses = RecordStatuses(vm);

        await vm.RefreshAsync();

        attempt.Should().Be(2);
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        cleaned.Should().Equal(1);
        statuses.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Error);
        AssertCommandAdmission(vm);

        statuses.Clear();
        await vm.RefreshAsync();

        attempt.Should().Be(3);
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(3);
        cleaned.Should().Equal(1);
        statuses.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Ready);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-014")]
    public async Task ARES_014_Refresh_While_Loading_Supersedes_The_Older_Loader()
    {
        using var hub = new MessageHub();
        var tokens = new List<CancellationToken>();
        var sources = new List<TaskCompletionSource<int>>();
        var cleaned = new List<int>();
        var vm = Create(hub, token =>
        {
            tokens.Add(token);
            var source = NewSource<int>();
            sources.Add(source);
            return source.Task;
        }, cleanup: cleaned.Add);

        var load = vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        var refresh = vm.RefreshAsync();

        tokens.Should().HaveCount(2);
        tokens[0].IsCancellationRequested.Should().BeTrue();
        tokens[1].IsCancellationRequested.Should().BeFalse();
        await load;
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        AssertCommandAdmission(vm);

        // The superseded loader ignores its cancellation; its late value is discarded.
        sources[0].SetResult(1);
        await WaitUntilAsync(() => cleaned.Count == 1);
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);

        sources[1].SetResult(2);
        await refresh;

        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(2);
        cleaned.Should().Equal(1);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-014")]
    public async Task ARES_014_Refresh_After_Disposal_Starts_No_Loader()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        });
        vm.Dispose();
        var notifications = RecordNotifications(vm);

        await vm.RefreshAsync();

        calls.Should().Be(0);
        notifications.Should().BeEmpty();
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
    }

    [Fact, Trait("Conformance", "ARES-015")]
    public async Task ARES_015_EnsureLoaded_From_Idle_Loads_Once()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return result.Task;
        });
        var statuses = RecordStatuses(vm);

        var ensure = vm.EnsureLoadedAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        calls.Should().Be(1);
        result.SetResult(42);
        await ensure;

        calls.Should().Be(1);
        statuses.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(42);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-015")]
    public async Task ARES_015_EnsureLoaded_From_Error_Retries_Once()
    {
        using var hub = new MessageHub();
        var attempt = 0;
        var cleaned = new List<int>();
        var vm = Create(hub, _ => ++attempt == 1
            ? Task.FromException<int>(new InvalidOperationException("offline"))
            : Task.FromResult(2), cleanup: cleaned.Add);
        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        var statuses = RecordStatuses(vm);

        await vm.EnsureLoadedAsync();

        attempt.Should().Be(2);
        statuses.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(2);
        cleaned.Should().BeEmpty();
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-015")]
    public async Task ARES_015_EnsureLoaded_From_Ready_Starts_Nothing()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        });
        await vm.LoadAsync();
        var notifications = RecordNotifications(vm);

        var ensure = vm.EnsureLoadedAsync();

        ensure.IsCompleted.Should().BeTrue();
        await ensure;
        calls.Should().Be(1);
        notifications.Should().BeEmpty();
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(1);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-015")]
    public async Task ARES_015_EnsureLoaded_While_Loading_Keeps_The_Current_Operation()
    {
        using var hub = new MessageHub();
        var result = NewSource<int>();
        var calls = 0;
        CancellationToken token = default;
        var vm = Create(hub, currentToken =>
        {
            calls++;
            token = currentToken;
            return result.Task;
        });
        var load = vm.LoadAsync();

        var ensure = vm.EnsureLoadedAsync();

        ensure.IsCompleted.Should().BeTrue();
        await ensure;
        load.IsCompleted.Should().BeFalse();
        calls.Should().Be(1);
        token.IsCancellationRequested.Should().BeFalse();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        AssertCommandAdmission(vm);

        result.SetResult(7);
        await load;

        calls.Should().Be(1);
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(7);
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-015")]
    public async Task ARES_015_EnsureLoaded_After_Disposal_Starts_No_Loader()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        });
        vm.Dispose();
        var notifications = RecordNotifications(vm);

        await vm.EnsureLoadedAsync();

        calls.Should().Be(0);
        notifications.Should().BeEmpty();
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
    }

    [Theory, Trait("Conformance", "ARES-016")]
    [InlineData(AsyncResourceRetention.DiscardPrevious)]
    [InlineData(AsyncResourceRetention.RetainPrevious)]
    public async Task ARES_016_Reset_From_Ready_Returns_Idle_And_Releases_Value(
        AsyncResourceRetention retention)
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        }, retention, cleaned.Add);
        await vm.LoadAsync();
        var notifications = RecordNotifications(vm);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        cleaned.Should().Equal(1);
        calls.Should().Be(1);
        notifications.Should().Equal(
            nameof(vm.State), nameof(vm.LoadCommand), nameof(vm.ReloadCommand), nameof(vm.CancelCommand));
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-016")]
    public async Task ARES_016_Reset_From_Value_Bearing_Error_Returns_Idle_And_Releases_Value()
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var attempt = 0;
        var vm = Create(hub, _ => ++attempt == 1
            ? Task.FromResult(1)
            : Task.FromException<int>(new InvalidOperationException("offline")),
            AsyncResourceRetention.RetainPrevious, cleaned.Add);
        await vm.LoadAsync();
        await vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.HasValue.Should().BeTrue();
        cleaned.Should().BeEmpty();
        var notifications = RecordNotifications(vm);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.HasValue.Should().BeFalse();
        cleaned.Should().Equal(1);
        notifications.Should().Equal(
            nameof(vm.State), nameof(vm.LoadCommand), nameof(vm.ReloadCommand), nameof(vm.CancelCommand));
        AssertCommandAdmission(vm);
    }

    [Theory, Trait("Conformance", "ARES-016")]
    [InlineData(AsyncResourceRetention.DiscardPrevious)]
    [InlineData(AsyncResourceRetention.RetainPrevious)]
    public async Task ARES_016_Reset_From_Valueless_Error_Returns_Idle(
        AsyncResourceRetention retention)
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromException<int>(new InvalidOperationException("offline"));
        }, retention, cleaned.Add);
        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Error);
        vm.State.HasValue.Should().BeFalse();
        var notifications = RecordNotifications(vm);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        cleaned.Should().BeEmpty();
        calls.Should().Be(1);
        notifications.Should().Equal(
            nameof(vm.State), nameof(vm.LoadCommand), nameof(vm.ReloadCommand), nameof(vm.CancelCommand));
        AssertCommandAdmission(vm);
    }

    [Theory, Trait("Conformance", "ARES-016")]
    [InlineData(AsyncResourceRetention.DiscardPrevious)]
    [InlineData(AsyncResourceRetention.RetainPrevious)]
    public async Task ARES_016_Reset_While_Loading_Cancels_Returns_Idle_And_Completes_Reload(
        AsyncResourceRetention retention)
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var calls = 0;
        CancellationToken token = default;
        var pending = NewSource<int>();
        var vm = Create(hub, currentToken =>
        {
            calls++;
            if (calls == 1) return Task.FromResult(1);
            token = currentToken;
            return pending.Task;
        }, retention, cleaned.Add);
        await vm.LoadAsync();
        var reload = vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        var notifications = RecordNotifications(vm);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        token.IsCancellationRequested.Should().BeTrue();
        cleaned.Should().Equal(1);
        calls.Should().Be(2);
        notifications.Should().Equal(
            nameof(vm.State), nameof(vm.LoadCommand), nameof(vm.ReloadCommand), nameof(vm.CancelCommand));
        AssertCommandAdmission(vm);
        await reload.WaitAsync(TimeSpan.FromSeconds(5));
    }

    [Fact, Trait("Conformance", "ARES-016")]
    public void ARES_016_Reset_From_Idle_Is_A_Silent_No_Op()
    {
        using var hub = new MessageHub();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        });
        var notifications = RecordNotifications(vm);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        calls.Should().Be(0);
        notifications.Should().BeEmpty();
        AssertCommandAdmission(vm);
    }

    [Fact, Trait("Conformance", "ARES-016")]
    public async Task ARES_016_Reset_After_Disposal_Is_A_Silent_No_Op()
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var calls = 0;
        var vm = Create(hub, _ =>
        {
            calls++;
            return Task.FromResult(1);
        }, cleanup: cleaned.Add);
        await vm.LoadAsync();
        vm.Dispose();
        cleaned.Should().Equal(1);
        var notifications = RecordNotifications(vm);

        vm.Reset();

        calls.Should().Be(1);
        cleaned.Should().Equal(1);
        notifications.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "ARES-017")]
    public async Task ARES_017_Reset_Releases_Ready_Value_Exactly_Once()
    {
        using var hub = new MessageHub();
        var cleaned = new List<int>();
        var vm = Create(hub, _ => Task.FromResult(1), cleanup: cleaned.Add);
        await vm.LoadAsync();

        vm.Reset();
        vm.Reset();
        vm.Dispose();

        cleaned.Should().Equal(1);
    }

    [Fact, Trait("Conformance", "ARES-017")]
    public async Task ARES_017_Reset_Makes_Retained_Reload_Stale_And_Cleans_Late_Value()
    {
        using var hub = new MessageHub();
        var late = NewSource<int>();
        var cleaned = new List<int>();
        var calls = 0;
        CancellationToken token = default;
        var vm = Create(hub, currentToken =>
        {
            calls++;
            if (calls == 1) return Task.FromResult(2);
            token = currentToken;
            return late.Task;
        }, AsyncResourceRetention.RetainPrevious, cleaned.Add);
        await vm.LoadAsync();
        vm.State.Value.Should().Be(2);
        var commandErrors = new List<Exception>();
        using var subscription = vm.ReloadCommand.Errors.Subscribe(commandErrors.Add);
        var stateChanges = 0;
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State)) stateChanges++;
        };
        vm.ReloadCommand.Execute(null);
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        vm.State.Value.Should().Be(2);
        stateChanges.Should().Be(1);

        vm.Reset();

        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        token.IsCancellationRequested.Should().BeTrue();
        cleaned.Should().Equal(2);
        stateChanges.Should().Be(2);
        AssertCommandAdmission(vm);

        await WaitUntilAsync(() => !vm.ReloadCommand.IsExecuting);
        late.SetResult(9);
        await WaitUntilAsync(() => cleaned.Count == 2);

        cleaned.Should().Equal(2, 9);
        calls.Should().Be(2);
        vm.State.Status.Should().Be(AsyncResourceStatus.Idle);
        vm.State.HasValue.Should().BeFalse();
        stateChanges.Should().Be(2);
        commandErrors.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "ARES-021")]
    public async Task ARES_021_Reset_Whose_Cleanup_Starts_A_Load_Publishes_One_State_Change()
    {
        using var hub = new MessageHub();
        var release = NewSource<int>();
        var calls = 0;
        var stateChanges = 0;
        Task? started = null;
        AsyncResourceVM<int> vm = null!;
        vm = Create(hub, _ => ++calls == 1 ? Task.FromResult(1) : release.Task, cleanup: value =>
        {
            if (value != 1 || started is not null) return;
            // The load publishes Loading on this thread before its first await.
            started = vm.LoadAsync();
            SpinWait.SpinUntil(() => Volatile.Read(ref stateChanges) == 1, HangGuard);
        });
        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State)) Interlocked.Increment(ref stateChanges);
        };

        vm.Reset();

        Volatile.Read(ref stateChanges).Should().Be(1);
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        started.Should().NotBeNull();

        release.SetResult(2);
        await started!.WaitAsync(HangGuard);
        vm.Dispose();
    }

    [Fact, Trait("Conformance", "ARES-021")]
    public async Task ARES_021_Reset_Whose_Cleanup_Disposes_Publishes_Nothing_Further()
    {
        using var hub = new MessageHub();
        var stateChanges = 0;
        int? changesAtCleanupEnd = null;
        AsyncResourceVM<int> vm = null!;
        vm = Create(hub, _ => Task.FromResult(1), cleanup: _ =>
        {
            vm.Dispose();
            changesAtCleanupEnd = stateChanges;
        });
        await vm.LoadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State)) stateChanges++;
        };

        vm.Reset();

        changesAtCleanupEnd.Should().NotBeNull("the cleanup ran");
        stateChanges.Should().Be(changesAtCleanupEnd);
        vm.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact, Trait("Conformance", "ARES-018")]
    public async Task ARES_018_Seeded_VM_Starts_Ready_Without_Loading()
    {
        using var hub = new MessageHub();
        var recorded = new List<string?>();
        using var subscription = hub.Messages
            .OfType<IPropertyChangedMessage<IComponentVM>>()
            .Subscribe(message => recorded.Add(message.PropertyName));
        var calls = 0;
        var next = NewSource<int>();
        var vm = new AsyncResourceVM<int>(
            "seeded",
            5,
            _ =>
            {
                calls++;
                return next.Task;
            },
            hub,
            new TestDispatcher());

        recorded.Should().BeEmpty("construction publishes no notification");
        calls.Should().Be(0);
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.HasValue.Should().BeTrue();
        vm.State.Value.Should().Be(5);
        vm.State.Error.Should().BeNull();
        vm.LoadCommand.CanExecute(null).Should().BeFalse();
        vm.ReloadCommand.CanExecute(null).Should().BeTrue();
        vm.CancelCommand.CanExecute(null).Should().BeFalse();

        await vm.LoadAsync();
        await vm.EnsureLoadedAsync();
        vm.Cancel();
        calls.Should().Be(0, "load, ensureLoaded and cancel start nothing from Ready");
        recorded.Should().BeEmpty();
        vm.State.Value.Should().Be(5);

        var reload = vm.ReloadAsync();
        vm.State.Status.Should().Be(AsyncResourceStatus.Loading);
        calls.Should().Be(1);
        next.SetResult(9);
        await reload;
        vm.State.Status.Should().Be(AsyncResourceStatus.Ready);
        vm.State.Value.Should().Be(9, "the first new value comes from a reload");

        var refreshed = new AsyncResourceVM<int>(
            "refreshed", 5, _ => Task.FromResult(6), hub, new TestDispatcher());
        await refreshed.EnsureLoadedAsync();
        refreshed.State.Value.Should().Be(5, "ensureLoaded starts no load from Ready");
        await refreshed.RefreshAsync();
        refreshed.State.Status.Should().Be(AsyncResourceStatus.Ready);
        refreshed.State.Value.Should().Be(6, "refresh reloads a seeded VM");

        var nullable = new AsyncResourceVM<string?>(
            "nullable", null, _ => Task.FromResult<string?>("loaded"), hub, new TestDispatcher());
        nullable.State.Status.Should().Be(AsyncResourceStatus.Ready);
        nullable.State.HasValue.Should().BeTrue();
        nullable.State.Value.Should().BeNull("a null seed is a legal accepted value when T admits it");
        nullable.LoadCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact, Trait("Conformance", "ARES-019")]
    public async Task ARES_019_Seed_Is_An_Accepted_Value_For_Retention_And_Cleanup()
    {
        using var hub = new MessageHub();

        // DiscardPrevious: the reload cleans the seed once at reload start, while the
        // state is value-less Loading. A cancel then restores Idle without a second cleanup.
        AsyncResourceVM<int>? discarding = null;
        var discardCleaned = new List<int>();
        var discardStates = new List<(AsyncResourceStatus Status, bool HasValue)>();
        var discardSource = NewSource<int>();
        discarding = new AsyncResourceVM<int>(
            "discard",
            7,
            _ => discardSource.Task,
            hub,
            new TestDispatcher(),
            cleanupValue: value =>
            {
                discardCleaned.Add(value);
                var state = discarding!.State;
                discardStates.Add((state.Status, state.HasValue));
            });
        var discardReload = discarding.ReloadAsync();
        discardCleaned.Should().Equal(7);
        discardStates.Should().Equal((AsyncResourceStatus.Loading, false));
        discarding.State.Status.Should().Be(AsyncResourceStatus.Loading);
        discarding.Cancel();
        await discardReload;
        discarding.State.Status.Should().Be(AsyncResourceStatus.Idle);
        discarding.Dispose();
        discardCleaned.Should().Equal(7);

        // RetainPrevious: Loading carries the seed. A cancel restores Ready(seed) without
        // cleanup, a failure keeps it in Error, and reset releases it once.
        AsyncResourceVM<int>? retaining = null;
        var retainCleaned = new List<int>();
        var retainSource = NewSource<int>();
        retaining = new AsyncResourceVM<int>(
            "retain",
            8,
            _ => retainSource.Task,
            hub,
            new TestDispatcher(),
            retention: AsyncResourceRetention.RetainPrevious,
            cleanupValue: retainCleaned.Add);
        var cancelled = retaining.ReloadAsync();
        retaining.State.Status.Should().Be(AsyncResourceStatus.Loading);
        retaining.State.HasValue.Should().BeTrue();
        retaining.State.Value.Should().Be(8);
        retaining.Cancel();
        await cancelled;
        retaining.State.Status.Should().Be(AsyncResourceStatus.Ready);
        retaining.State.Value.Should().Be(8);
        retainCleaned.Should().BeEmpty("a cancel restores the seed without cleanup");

        retainSource = NewSource<int>();
        var failed = retaining.ReloadAsync();
        retainSource.SetException(new InvalidOperationException("load failed"));
        await failed;
        retaining.State.Status.Should().Be(AsyncResourceStatus.Error);
        retaining.State.HasValue.Should().BeTrue();
        retaining.State.Value.Should().Be(8);
        retaining.State.Error.Should().NotBeNull();
        retainCleaned.Should().BeEmpty("a failure keeps the seed in Error without cleanup");

        retaining.Reset();
        retaining.Reset();
        retaining.Dispose();
        retainCleaned.Should().Equal(8);

        // RetainPrevious: a replacing success cleans the seed once; disposal cleans the new value once.
        var replaced = new List<int>();
        var replacing = new AsyncResourceVM<int>(
            "replace",
            10,
            _ => Task.FromResult(11),
            hub,
            new TestDispatcher(),
            retention: AsyncResourceRetention.RetainPrevious,
            cleanupValue: replaced.Add);
        await replacing.ReloadAsync();
        replaced.Should().Equal(10);
        replacing.State.Value.Should().Be(11);
        replacing.Dispose();
        replacing.Dispose();
        replaced.Should().Equal(10, 11);

        // Disposal and reset each clean a seeded value once, however many times they run.
        var disposed = new List<int>();
        var disposing = new AsyncResourceVM<int>(
            "dispose", 12, _ => Task.FromResult(0), hub, new TestDispatcher(), cleanupValue: disposed.Add);
        disposing.Dispose();
        disposing.Dispose();
        disposed.Should().Equal(12);

        var resetCleaned = new List<int>();
        var resetting = new AsyncResourceVM<int>(
            "reset", 13, _ => Task.FromResult(0), hub, new TestDispatcher(), cleanupValue: resetCleaned.Add);
        resetting.Reset();
        resetting.Reset();
        resetting.Dispose();
        resetCleaned.Should().Equal(13);

        // If construction throws, no value was transferred and VMx cleans nothing.
        var thrown = new List<int>();
        Action construct = () => _ = new AsyncResourceVM<int>(
            "throws", 14, null!, hub, new TestDispatcher(), cleanupValue: thrown.Add);
        construct.Should().Throw<ArgumentNullException>();
        thrown.Should().BeEmpty("the seed is owned only once construction returns");
    }

    private static List<AsyncResourceStatus> RecordStatuses(AsyncResourceVM<int> vm)
    {
        var statuses = new List<AsyncResourceStatus>();
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(vm.State)) statuses.Add(vm.State.Status);
        };
        return statuses;
    }

    private static List<string?> RecordNotifications(AsyncResourceVM<int> vm)
    {
        var notifications = new List<string?>();
        vm.PropertyChanged += (_, e) => notifications.Add(e.PropertyName);
        vm.LoadCommand.CanExecuteChanged += (_, _) => notifications.Add(nameof(vm.LoadCommand));
        vm.ReloadCommand.CanExecuteChanged += (_, _) => notifications.Add(nameof(vm.ReloadCommand));
        vm.CancelCommand.CanExecuteChanged += (_, _) => notifications.Add(nameof(vm.CancelCommand));
        return notifications;
    }

    // spec/23 §4: after each call settles, load is enabled only in Idle, reload only
    // outside Idle, and cancel only in Loading.
    private static void AssertCommandAdmission(AsyncResourceVM<int> vm)
    {
        var status = vm.State.Status;
        vm.LoadCommand.CanExecute(null).Should().Be(status == AsyncResourceStatus.Idle);
        vm.ReloadCommand.CanExecute(null).Should().Be(status != AsyncResourceStatus.Idle);
        vm.CancelCommand.CanExecute(null).Should().Be(status == AsyncResourceStatus.Loading);
    }

    [Fact, Trait("Conformance", "ARES-020")]
    public void ARES_020_Value_Or_Follows_The_State_Shape()
    {
        var failure = new InvalidOperationException("offline");
        var cases = new (AsyncResourceState<string?> State, string? Expected)[]
        {
            (AsyncResourceState<string?>.Idle(), "fallback"),
            (AsyncResourceState<string?>.Loading(), "fallback"),
            (AsyncResourceState<string?>.Loading("kept"), "kept"),
            (AsyncResourceState<string?>.Ready("ready"), "ready"),
            (AsyncResourceState<string?>.Ready(null), null),
            (AsyncResourceState<string?>.Failed(failure), "fallback"),
            (AsyncResourceState<string?>.Failed("kept", failure), "kept"),
            (AsyncResourceState<string?>.Failed(null, failure), null),
        };
        foreach (var (state, expected) in cases)
            state.ValueOr("fallback").Should().Be(expected);
    }

    [Fact, Trait("Conformance", "ARES-022")]
    public void ARES_022_Reports_The_Component_Type()
    {
        using var vm = Create(new TestHub(), _ => Task.FromResult(1));

        vm.Type.Should().Be(ViewModelType.Component);
    }
}
