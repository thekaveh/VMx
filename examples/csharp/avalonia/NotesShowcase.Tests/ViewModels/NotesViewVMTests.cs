using System.Reactive.Concurrency;
using System.Reactive.Linq;
using Microsoft.Reactive.Testing;
using NotesShowcase.Models;
using NotesShowcase.ViewModels;
using VMx.Commands;
using VMx.Components;
using VMx.Dialogs;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.State;
using Xunit;

namespace NotesShowcase.Tests.ViewModels;

public sealed class NotesViewVMTests
{
    private static NotesViewVM BuildVM(
        INoteRepository repo,
        IScheduler? searchScheduler = null,
        TimeSpan? debounce = null)
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        return NotesViewVM.Builder()
            .Name("notes")
            .Services(hub, dispatcher)
            .Repository(repo)
            .PageSize(5)
            .SearchDebounce(debounce ?? TimeSpan.FromMilliseconds(150))
            .SearchScheduler(searchScheduler ?? ImmediateScheduler.Instance)
            .Build();
    }

    private static async Task<(NotesViewVM vm, InMemoryNoteRepository repo)> BuildAndBindAsync(
        string notebookId = "nb-reviews",
        IScheduler? searchScheduler = null,
        TimeSpan? debounce = null)
    {
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero);
        var vm = BuildVM(repo, searchScheduler, debounce);
        vm.Construct();
        await vm.BindToAsync(notebookId);
        return (vm, repo);
    }

    [Fact]
    public async Task BindToAsync_loads_notes_for_the_notebook()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        Assert.NotEmpty(vm.VisibleItems);
        Assert.All(vm.FilteredItems, n => Assert.Equal("nb-reviews", n.Model.NotebookId));
        Assert.Equal("nb-reviews", vm.BoundNotebookId);
    }

    [Fact]
    public async Task PageSize_5_yields_two_pages_for_seven_reviews_notes()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        // 7 review notes / page-size 5 => 2 pages
        Assert.Equal(2, vm.PageCount);
        Assert.Equal(5, vm.VisibleItems.Count);
        vm.MoveToNextPageCommand.Execute(null);
        Assert.Equal(2, vm.VisibleItems.Count);
    }

    [Fact]
    public async Task Recomputing_the_filter_keeps_the_current_page()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        vm.MoveToNextPageCommand.Execute(null);
        Assert.Equal(1, vm.CurrentPageIndex);

        // A filter that keeps every note still recomputes the filtered list.
        vm.Filter = _ => true;

        Assert.Equal(1, vm.CurrentPageIndex);
        Assert.Equal(2, vm.VisibleItems.Count);
    }

    [Fact]
    public async Task Pagination_no_op_at_boundaries()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var first = vm.CurrentPageIndex;
        Assert.False(vm.MoveToFirstPageCommand.CanExecute(null));
        Assert.False(vm.MoveToPreviousPageCommand.CanExecute(null));
        Assert.True(vm.MoveToNextPageCommand.CanExecute(null));
        Assert.True(vm.MoveToLastPageCommand.CanExecute(null));
        vm.MoveToFirstPageCommand.Execute(null);
        Assert.Equal(first, vm.CurrentPageIndex);
        vm.MoveToLastPageCommand.Execute(null);
        var last = vm.CurrentPageIndex;
        Assert.True(vm.MoveToFirstPageCommand.CanExecute(null));
        Assert.True(vm.MoveToPreviousPageCommand.CanExecute(null));
        Assert.False(vm.MoveToNextPageCommand.CanExecute(null));
        Assert.False(vm.MoveToLastPageCommand.CanExecute(null));
        vm.MoveToNextPageCommand.Execute(null);
        Assert.Equal(last, vm.CurrentPageIndex);
    }

    [Fact]
    public async Task ShowStarredOnly_filter_restricts_to_starred_notes()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        vm.ShowStarredOnly = true;
        Assert.All(vm.FilteredItems, n => Assert.True(n.Starred));
        Assert.NotEmpty(vm.FilteredItems); // nb-reviews has 2 starred per seed
    }

    [Fact]
    public async Task ShowStarredOnly_false_restores_all_notes()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        vm.ShowStarredOnly = true;
        var starredCount = vm.FilteredItems.Count;
        vm.ShowStarredOnly = false;
        Assert.True(vm.FilteredItems.Count > starredCount);
    }

    [Fact]
    public async Task Filter_predicate_restricts_visible_items()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        vm.Filter = n => n.Title.Contains("Q1");
        Assert.Single(vm.FilteredItems);
        Assert.Contains("Q1", vm.FilteredItems[0].Title);
        vm.Filter = null;
        Assert.True(vm.FilteredItems.Count > 1);
    }

    [Fact]
    public async Task BindToAsync_to_different_notebook_swaps_items()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var beforeIds = vm.FilteredItems.Select(i => i.NoteId).ToList();
        await vm.BindToAsync("nb-work");
        var afterIds = vm.FilteredItems.Select(i => i.NoteId).ToList();
        Assert.NotEqual(beforeIds, afterIds);
        Assert.All(vm.FilteredItems, n => Assert.Equal("nb-work", n.Model.NotebookId));
    }

    [Fact]
    public async Task IsEmpty_true_when_filter_excludes_everything()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        Assert.False(vm.IsEmptyDerived.Value);
        vm.Filter = _ => false;
        Assert.True(vm.IsEmpty);
        Assert.True(vm.IsEmptyDerived.Value);
        Assert.Empty(vm.VisibleItems);
    }

    [Fact]
    public async Task PageLabel_reflects_current_page_and_count()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        Assert.Equal("Page 1 of 2", vm.PageLabel);
        Assert.Equal("Page 1 of 2", vm.PageLabelDerived.Value);
        vm.MoveToNextPageCommand.Execute(null);
        Assert.Equal("Page 2 of 2", vm.PageLabel);
        Assert.Equal("Page 2 of 2", vm.PageLabelDerived.Value);
    }

    [Fact]
    public async Task Search_debounced_via_TestScheduler_only_emits_after_window()
    {
        var ts = new TestScheduler();
        var (vm, _) = await BuildAndBindAsync(
            "nb-reviews",
            searchScheduler: ts,
            debounce: TimeSpan.FromMilliseconds(150));
        // Initial: 7 visible (across 2 pages — 5 on page 1).
        var before = vm.FilteredItems.Count;
        Assert.True(before > 1);

        vm.SearchTerm = "Q1";
        // Before the debounce window elapses, the recompute hasn't fired yet,
        // so FilteredItems still reflects the prior term ("").
        ts.AdvanceBy(TimeSpan.FromMilliseconds(50).Ticks);
        Assert.Equal(before, vm.FilteredItems.Count);
        // Advance past the 150 ms debounce window.
        ts.AdvanceBy(TimeSpan.FromMilliseconds(150).Ticks);
        Assert.Single(vm.FilteredItems);
        Assert.Contains("Q1", vm.FilteredItems[0].Title);
    }

    [Fact]
    public async Task SearchTerm_publishes_one_change_and_none_for_the_same_value()
    {
        // Parity with the Python, TypeScript, and Swift showcases (#763): a
        // real change publishes once; a same-value write-back stays silent.
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var hubChanges = new List<string>();
        var localChanges = new List<string?>();
        using var sub = vm.Hub.Messages
            .OfType<PropertyChangedMessage<IComponentVM>>()
            .Where(m => ReferenceEquals(m.Sender, vm))
            .Subscribe(m => hubChanges.Add(m.PropertyName));
        vm.PropertyChanged += (_, e) => localChanges.Add(e.PropertyName);

        vm.SearchTerm = "Q1";
        Assert.Single(hubChanges, nameof(NotesViewVM.SearchTerm));
        Assert.Single(localChanges, nameof(NotesViewVM.SearchTerm));

        hubChanges.Clear();
        localChanges.Clear();
        vm.SearchTerm = "Q1";
        Assert.DoesNotContain(nameof(NotesViewVM.SearchTerm), hubChanges);
        Assert.DoesNotContain(nameof(NotesViewVM.SearchTerm), localChanges);
    }

    [Fact]
    public async Task Current_setter_emits_PropertyChanged_and_is_idempotent()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var first = vm.VisibleItems[0];
        vm.Current = first;
        Assert.Same(first, vm.Current);
        vm.Current = first; // idempotent
        Assert.Same(first, vm.Current);
        vm.Current = null;
        Assert.Null(vm.Current);
    }

    [Fact]
    public async Task A_search_that_hides_the_current_note_keeps_it_and_reselects_it_when_it_shows_again()
    {
        // ADR-0201 §2.1: a refilter never changes Current. When the note goes
        // back into the visible slice, Current is raised again so a bound list
        // selects the row again.
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var note = vm.VisibleItems.Single(n => n.Title == "Vendor shortlist");
        vm.Current = note;
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        vm.SearchTerm = "Q1";

        Assert.Same(note, vm.Current);
        Assert.DoesNotContain(note, vm.VisibleItems);

        raised.Clear();
        vm.SearchTerm = string.Empty;

        Assert.Same(note, vm.Current);
        Assert.Contains(note, vm.VisibleItems);
        Assert.Contains(nameof(NotesViewVM.Current), raised);
    }

    [Fact]
    public async Task A_page_change_keeps_the_current_note()
    {
        // ADR-0201 §2.1: a page change never changes Current.
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var note = vm.VisibleItems[0];
        vm.Current = note;

        vm.MoveToNextPageCommand.Execute(null);

        Assert.Same(note, vm.Current);
        Assert.DoesNotContain(note, vm.VisibleItems);

        vm.MoveToPreviousPageCommand.Execute(null);

        Assert.Same(note, vm.Current);
        Assert.Contains(note, vm.VisibleItems);
    }

    [Fact]
    public async Task Reconstruct_resets_lifecycle_and_keeps_items_via_rebind()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var before = vm.FilteredItems.Count;
        vm.Reconstruct();
        // After reconstruct the prior items were torn down — a rebind restores them.
        await vm.BindToAsync("nb-reviews");
        Assert.Equal(before, vm.FilteredItems.Count);
    }

    // ── end-to-end delete-path coverage: end-to-end delete pathway coverage ────────
    // The full pathway (repo.DeleteNoteAsync → remove from _inner → clear
    // Current → dispose) had 0 % coverage. Drive it through NoteVM's
    // DeleteCommand (the only public entry-point to NotesViewVM.DeleteNote).

    [Fact]
    public async Task DeleteNoteAsync_removes_from_inner_and_clears_current_and_persists()
    {
        var seed = SeedData.Build();
        var repo = new InMemoryNoteRepository(
            seed,
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero,
            saveNoteDelay: TimeSpan.Zero,
            deleteNoteDelay: TimeSpan.Zero);
        var hub = new VMx.Services.MessageHub();
        var dispatcher = new VMx.Services.RxDispatcher(
            System.Reactive.Concurrency.ImmediateScheduler.Instance,
            System.Reactive.Concurrency.ImmediateScheduler.Instance);
        var vm = NotesViewVM.Builder()
            .Name("notes").Services(hub, dispatcher).Repository(repo).PageSize(5)
            .Build();
        vm.Construct();
        await vm.BindToAsync("nb-personal");
        var before = vm.Inner.Count;
        var target = vm.Inner[0];
        vm.Current = target;

        // Drive delete through NoteVM.DeleteCommand (raw, no confirm wrapped
        // for this test build) — this is the path NotesListView.axaml fires
        // when the user clicks the delete button next to a note.
        target.DeleteCommand.Execute(null);
        // Repo delete is awaited inside DeleteNoteAsyncInternal; wait for the
        // continuation to remove the row.
        await TestWait.WaitUntilAsync(() => vm.Inner.Count == before - 1);

        Assert.Equal(before - 1, vm.Inner.Count);
        Assert.Null(vm.Current);
        // Persistence check: the repo no longer returns the deleted note.
        var reload = await repo.LoadNotesAsync("nb-personal");
        Assert.DoesNotContain(reload, n => n.Id == target.NoteId);
    }

    [Fact]
    public async Task A_deleted_note_leaves_the_composite_and_the_view_and_reaches_Disposed()
    {
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero,
            saveNoteDelay: TimeSpan.Zero,
            deleteNoteDelay: TimeSpan.Zero);
        var vm = BuildVM(repo);
        vm.Construct();
        await vm.BindToAsync("nb-personal");
        var target = vm.Inner[0];

        target.DeleteCommand.Execute(null);
        await TestWait.WaitUntilAsync(() => target.Status == ConstructionStatus.Disposed);

        Assert.DoesNotContain(target, vm.Inner);
        Assert.DoesNotContain(target, vm.FilteredItems);
        Assert.Equal(ConstructionStatus.Disposed, target.Status);
        vm.Dispose();
    }

    [Fact]
    public async Task Replacing_the_notebook_disposes_the_previous_notes_and_auto_constructs_the_new_ones()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var previous = vm.Inner.ToArray();
        vm.Current = previous[0];

        await vm.BindToAsync("nb-work");

        Assert.All(previous, note => Assert.Equal(ConstructionStatus.Disposed, note.Status));
        Assert.NotEmpty(vm.Inner);
        Assert.All(vm.Inner, note => Assert.Equal("nb-work", note.Model.NotebookId));
        Assert.All(vm.Inner, note => Assert.Equal(ConstructionStatus.Constructed, note.Status));
        Assert.Null(vm.Current);
        vm.Dispose();
    }

    // Spec §8.3.2 / ADR-0145: awaiting a ConfirmationDecoratorCommand over an
    // async inner command waits for the inner operation. The note's confirmed
    // delete therefore resumes only after the repository delete finishes.
    [Fact]
    public async Task Awaited_confirmed_delete_completes_only_after_the_gated_repository_delete()
    {
        var repo = new GatedDeleteRepository(new InMemoryNoteRepository(
            SeedData.Build(),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero,
            saveNoteDelay: TimeSpan.Zero,
            deleteNoteDelay: TimeSpan.Zero));
        var vm = NotesViewVM.Builder()
            .Name("notes")
            .Services(new MessageHub(), new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance))
            .Repository(repo)
            .DialogService(new AcceptingDialogService())
            .PageSize(5)
            .Build();
        vm.Construct();
        await vm.BindToAsync("nb-personal");
        var before = vm.Inner.Count;
        var target = vm.Inner[0];
        var delete = Assert.IsType<ConfirmationDecoratorCommand>(target.DeleteCommand);

        var awaited = delete.ExecuteAsync(null);
        Assert.Equal(target.NoteId, await repo.DeleteStarted.WaitAsync(TimeSpan.FromSeconds(5)));

        Assert.False(awaited.IsCompleted, "the confirmed delete is still waiting on the repository");
        Assert.Equal(before, vm.Inner.Count);

        repo.ReleaseDelete();
        await awaited.WaitAsync(TimeSpan.FromSeconds(5));

        // No polling: the awaited call resumed after the repository delete and
        // the list removal that follows it.
        Assert.Equal(before - 1, vm.Inner.Count);
        Assert.DoesNotContain(vm.Inner, n => n.NoteId == target.NoteId);
        var reload = await repo.LoadNotesAsync("nb-personal");
        Assert.DoesNotContain(reload, n => n.Id == target.NoteId);
        vm.Dispose();
    }

    private sealed class AcceptingDialogService : IDialogService
    {
        public Task<string?> PickFileToOpen(FileFilter? filter, string? title)
            => Task.FromResult<string?>(null);
        public Task<string?> PickFileToSave(FileFilter? filter, string? title, string? suggestedName)
            => Task.FromResult<string?>(null);
        public Task<bool> Confirm(string message, string? title = null)
            => Task.FromResult(true);
        public Task Notify(string message, string? title = null, NotificationSeverity severity = NotificationSeverity.Info)
            => Task.CompletedTask;
    }

    // Holds every DeleteNoteAsync call until ReleaseDelete, then forwards it.
    private sealed class GatedDeleteRepository : INoteRepository
    {
        private readonly INoteRepository _inner;
        private readonly TaskCompletionSource<string> _deleteStarted =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _release =
            new(TaskCreationOptions.RunContinuationsAsynchronously);

        public GatedDeleteRepository(INoteRepository inner) => _inner = inner;

        public Task<string> DeleteStarted => _deleteStarted.Task;

        public void ReleaseDelete() => _release.TrySetResult();

        public Task<(IReadOnlyList<NotebookModel> Notebooks, IReadOnlyList<NoteModel> Notes)> LoadAllAsync(CancellationToken ct = default)
            => _inner.LoadAllAsync(ct);
        public Task<IReadOnlyList<NoteModel>> LoadNotesAsync(string notebookId, CancellationToken ct = default)
            => _inner.LoadNotesAsync(notebookId, ct);
        public Task<NoteSearchPage> SearchNotesAsync(string term, string? token, int pageSize, CancellationToken ct = default)
            => _inner.SearchNotesAsync(term, token, pageSize, ct);
        public Task SaveNoteAsync(NoteModel note, CancellationToken ct = default)
            => _inner.SaveNoteAsync(note, ct);
        public async Task DeleteNoteAsync(string id, CancellationToken ct = default)
        {
            _deleteStarted.TrySetResult(id);
            await _release.Task.WaitAsync(ct).ConfigureAwait(false);
            await _inner.DeleteNoteAsync(id, ct).ConfigureAwait(false);
        }
        public Task AddNotebookAsync(NotebookModel notebook, CancellationToken ct = default)
            => _inner.AddNotebookAsync(notebook, ct);
        public Task ExportAsync(IReadOnlyList<NotebookModel> notebooks, IReadOnlyList<NoteModel> notes, string path, CancellationToken ct = default)
            => _inner.ExportAsync(notebooks, notes, path, ct);
    }

    [Fact]
    public async Task Repository_search_notes_returns_token_pages_over_all_notes()
    {
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadNotesDelay: TimeSpan.Zero);

        var first = await repo.SearchNotesAsync("review", token: null, pageSize: 2);

        Assert.Equal(2, first.Items.Count);
        Assert.Equal("2", first.NextToken);
        Assert.All(first.Items, n =>
            Assert.Contains("review", $"{n.Title} {n.Body} {string.Join(" ", n.Tags)}".ToLowerInvariant()));

        var second = await repo.SearchNotesAsync("review", first.NextToken, pageSize: 2);

        Assert.NotEmpty(second.Items);
        Assert.NotEqual(first.Items[0].Id, second.Items[0].Id);
    }

    [Fact]
    public async Task Repository_search_notes_rejects_malformed_and_extreme_offsets()
    {
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadNotesDelay: TimeSpan.Zero);
        var first = await repo.SearchNotesAsync("review", token: null, pageSize: 2);

        var malformed = await repo.SearchNotesAsync("review", token: "2junk", pageSize: 2);
        var extreme = await repo.SearchNotesAsync(
            "review", token: int.MaxValue.ToString(), pageSize: int.MaxValue);

        Assert.Equal(first.Items, malformed.Items);
        Assert.Empty(extreme.Items);
        Assert.Null(extreme.NextToken);
    }

    [Fact]
    public async Task Direct_dispose_releases_live_note_children_and_binding_state()
    {
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadNotesDelay: TimeSpan.Zero);
        var vm = BuildVM(repo);
        vm.Construct();
        await vm.BindToAsync("nb-personal");
        var children = vm.Inner.ToArray();

        vm.Dispose();

        Assert.NotEmpty(children);
        Assert.All(children, child => Assert.Equal(ConstructionStatus.Disposed, child.Status));
        Assert.Empty(vm.Inner);
        Assert.Null(vm.BoundNotebookId);
    }

    [Fact]
    public async Task GlobalSearchVM_refreshes_resets_terms_and_loads_more()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadNotesDelay: TimeSpan.Zero);
        var vm = GlobalSearchVM.Builder()
            .Name("global-search")
            .Services(hub, dispatcher)
            .Repository(repo)
            .PageSize(2)
            .Build();

        vm.SearchTerm = "review";
        await vm.RefreshCommand.ExecuteAsync();
        Assert.Equal(2, vm.Results.Count);
        Assert.True(vm.HasMore);

        await vm.LoadMoreCommand.ExecuteAsync();
        Assert.True(vm.Results.Count > 2);
        var replacedResults = vm.Results.ToArray();

        vm.SearchTerm = "travel";
        await vm.RefreshCommand.ExecuteAsync();
        Assert.All(vm.Results, n => Assert.Equal("nb-personal", n.Model.NotebookId));
        var finalResults = vm.Results.ToArray();
        vm.Dispose();
        Assert.All(replacedResults.Concat(finalResults), result =>
            Assert.Equal(ConstructionStatus.Disposed, result.Status));
    }

    [Fact]
    public async Task GlobalSearchVM_keeps_loaded_results_across_an_unchanged_term_refresh()
    {
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var repo = new InMemoryNoteRepository(SeedData.Build(), loadNotesDelay: TimeSpan.Zero);
        var vm = GlobalSearchVM.Builder()
            .Name("global-search")
            .Services(new MessageHub(), dispatcher)
            .Repository(repo)
            .PageSize(1)
            .Build();

        vm.SearchTerm = "review";
        await vm.RefreshCommand.ExecuteAsync();
        await vm.LoadMoreCommand.ExecuteAsync();
        var loaded = vm.Results.Select(n => n.Model.Id).ToArray();
        Assert.Equal(2, loaded.Length);

        await vm.RefreshCommand.ExecuteAsync();
        Assert.Equal(loaded, vm.Results.Select(n => n.Model.Id));

        await vm.LoadMoreCommand.ExecuteAsync();
        var ids = vm.Results.Select(n => n.Model.Id).ToArray();
        Assert.Equal(loaded, ids.Take(2));
        Assert.Equal(3, ids.Length);
        Assert.Equal(ids.Length, ids.Distinct().Count());
        vm.Dispose();
    }

    // Records every SearchNotesAsync call. Calls made while Hold is on wait until Release.
    private sealed class HeldSearchRepository : INoteRepository
    {
        private readonly InMemoryNoteRepository _inner =
            new(SeedData.Build(), loadNotesDelay: TimeSpan.Zero);
        private readonly object _gate = new();
        private readonly List<(string Term, string? Token)> _searches = [];
        private TaskCompletionSource _open = OpenGate();

        public IReadOnlyList<(string Term, string? Token)> Searches
        {
            get
            {
                lock (_gate)
                {
                    return _searches.ToArray();
                }
            }
        }

        public void Hold()
        {
            lock (_gate)
            {
                _open = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            }
        }

        public void Release()
        {
            lock (_gate)
            {
                _open.TrySetResult();
            }
        }

        private static TaskCompletionSource OpenGate()
        {
            var gate = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            gate.SetResult();
            return gate;
        }

        public async Task<NoteSearchPage> SearchNotesAsync(
            string term, string? token, int pageSize, CancellationToken ct = default)
        {
            Task open;
            lock (_gate)
            {
                _searches.Add((term, token));
                open = _open.Task;
            }
            await open.WaitAsync(ct).ConfigureAwait(false);
            return await _inner.SearchNotesAsync(term, token, pageSize, ct).ConfigureAwait(false);
        }

        public Task<(IReadOnlyList<NotebookModel> Notebooks, IReadOnlyList<NoteModel> Notes)> LoadAllAsync(CancellationToken ct = default)
            => _inner.LoadAllAsync(ct);
        public Task<IReadOnlyList<NoteModel>> LoadNotesAsync(string notebookId, CancellationToken ct = default)
            => _inner.LoadNotesAsync(notebookId, ct);
        public Task SaveNoteAsync(NoteModel note, CancellationToken ct = default)
            => _inner.SaveNoteAsync(note, ct);
        public Task DeleteNoteAsync(string id, CancellationToken ct = default)
            => _inner.DeleteNoteAsync(id, ct);
        public Task AddNotebookAsync(NotebookModel notebook, CancellationToken ct = default)
            => _inner.AddNotebookAsync(notebook, ct);
        public Task ExportAsync(IReadOnlyList<NotebookModel> notebooks, IReadOnlyList<NoteModel> notes, string path, CancellationToken ct = default)
            => _inner.ExportAsync(notebooks, notes, path, ct);
    }

    private static GlobalSearchVM BuildGlobalSearch(INoteRepository repo)
    {
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        return GlobalSearchVM.Builder()
            .Name("global-search")
            .Services(new MessageHub(), dispatcher)
            .Repository(repo)
            .PageSize(1)
            .Build();
    }

    private static bool MatchesTerm(NoteVM note, string term)
        => NoteSearch.Matches(note.Model, term);

    [Fact]
    public async Task GlobalSearchVM_notifies_once_per_changed_term_and_searches_with_it()
    {
        var repo = new HeldSearchRepository();
        var vm = BuildGlobalSearch(repo);
        var changed = new List<string>();
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(GlobalSearchVM.SearchTerm)) changed.Add(vm.SearchTerm);
        };

        vm.SearchTerm = "review";
        vm.SearchTerm = "review";
        Assert.Equal(new[] { "review" }, changed);

        vm.Search();
        await TestWait.WaitUntilAsync(() => repo.Searches.Count == 1 && !vm.RefreshCommand.IsExecuting);
        Assert.Equal(new (string Term, string? Token)[] { ("review", null) }, repo.Searches);
        vm.Dispose();
    }

    [Fact]
    public async Task GlobalSearchVM_disposes_each_result_it_lets_go_across_fifty_searches()
    {
        // Fifty distinct terms: the single letters a-z (e last), and the doubled letters aa-xx.
        var terms = Enumerable.Range(0, 26).Where(i => i != 4)
            .Select(i => ((char)('a' + i)).ToString())
            .Concat(Enumerable.Range(0, 24).Select(i => new string((char)('a' + i), 2)))
            .Append("e")
            .ToArray();
        var repo = new InMemoryNoteRepository(SeedData.Build(), loadNotesDelay: TimeSpan.Zero);
        var vm = BuildGlobalSearch(repo);

        // Every result that appeared in Results, after any refresh, is recorded.
        var seen = new HashSet<NoteVM>(ReferenceEqualityComparer.Instance);
        foreach (var term in terms)
        {
            vm.SearchTerm = term;
            await vm.RefreshCommand.ExecuteAsync();
            seen.UnionWith(vm.Results);
        }
        var held = vm.Results.ToArray();
        var heldSet = new HashSet<NoteVM>(held, ReferenceEqualityComparer.Instance);
        var released = seen.Where(result => !heldSet.Contains(result)).ToArray();

        Assert.NotEmpty(released);
        Assert.NotEmpty(held);
        Assert.All(released, result =>
            Assert.Equal(ConstructionStatus.Disposed, result.Status));
        Assert.All(held, result =>
            Assert.NotEqual(ConstructionStatus.Disposed, result.Status));

        vm.Dispose();
        Assert.All(held, result =>
            Assert.Equal(ConstructionStatus.Disposed, result.Status));
    }

    [Fact]
    public async Task GlobalSearchVM_loads_more_for_the_term_of_the_loaded_pages_after_an_unsearched_term_edit()
    {
        var repo = new HeldSearchRepository();
        var vm = BuildGlobalSearch(repo);

        vm.SearchTerm = "review";
        await vm.RefreshCommand.ExecuteAsync();
        // The view writes SearchTerm on each keystroke. Only the Search button refreshes.
        vm.SearchTerm = "plan";
        await vm.LoadMoreCommand.ExecuteAsync();

        Assert.Equal(
            new (string Term, string? Token)[] { ("review", null), ("review", "1") },
            repo.Searches);
        Assert.Equal(2, vm.Results.Count);
        Assert.All(vm.Results, n => Assert.True(MatchesTerm(n, "review"), n.Model.Id));
        vm.Dispose();
    }

    [Fact]
    public async Task GlobalSearchVM_drops_the_old_term_pages_when_a_new_term_first_page_matches_them()
    {
        var repo = new HeldSearchRepository();
        var vm = BuildGlobalSearch(repo);

        await vm.RefreshCommand.ExecuteAsync();
        await vm.LoadMoreCommand.ExecuteAsync();
        Assert.Equal(new[] { "note-01", "note-02" }, vm.Results.Select(n => n.Model.Id));
        // The first "review" page is note-01 again, the head of the loaded pages.
        vm.SearchTerm = "review";
        await vm.RefreshCommand.ExecuteAsync();
        await vm.LoadMoreCommand.ExecuteAsync();

        Assert.Equal(
            new (string Term, string? Token)[] { ("review", null), ("review", "1") },
            repo.Searches.TakeLast(2));
        Assert.Equal(2, vm.Results.Count);
        Assert.All(vm.Results, n => Assert.True(MatchesTerm(n, "review"), n.Model.Id));
        vm.Dispose();
    }

    [Fact]
    public async Task GlobalSearchVM_ends_on_the_current_term_when_load_more_runs_during_a_refresh()
    {
        var repo = new HeldSearchRepository();
        var vm = BuildGlobalSearch(repo);

        vm.SearchTerm = "review";
        await vm.RefreshCommand.ExecuteAsync();
        repo.Hold();
        vm.SearchTerm = "plan";
        vm.Search();
        await TestWait.WaitUntilAsync(() => repo.Searches.Count == 2);
        Assert.True(vm.RefreshCommand.IsExecuting, "the refresh waits in the repository");
        vm.LoadMoreCommand.Execute(null);
        repo.Release();

        bool Idle() => !vm.RefreshCommand.IsExecuting && !vm.LoadMoreCommand.IsExecuting;
        await TestWait.WaitUntilAsync(Idle);
        await Task.Delay(50);
        await TestWait.WaitUntilAsync(Idle);

        var results = vm.Results;
        var ids = string.Join(", ", results.Select(n => n.Model.Id));
        Assert.NotEmpty(results);
        var sharedTerms = new[] { "review", "plan" }
            .Where(term => results.All(n => MatchesTerm(n, term)))
            .ToArray();
        Assert.True(sharedTerms.Length > 0, $"results {ids} mix two terms");
        Assert.Equal(new[] { "plan" }, sharedTerms);
        vm.Dispose();
    }

    // One search rule across flavors (#1330). Note A is "Auth migration plan"
    // (tags security, q2) and note B is "Standup notes" (no tags), with their
    // seed bodies. The term is trimmed, an empty term matches every note, and
    // a note matches when its title, its body or one tag contains the term,
    // ignoring case.
    public static TheoryData<string, string[]> SearchRuleCases => new()
    {
        { "plan ", new[] { "Auth migration plan" } },
        { "  ", new[] { "Auth migration plan", "Standup notes" } },
        { "notes (seed", Array.Empty<string>() },
    };

    private static InMemoryNoteRepository SearchRuleRepository()
    {
        var (notebooks, notes) = SeedData.Build();
        var picked = notes
            .Where(n => n.Id is "note-02" or "note-08")
            .Select(n => n with { NotebookId = "nb-reviews" })
            .ToList();
        return new InMemoryNoteRepository(
            (notebooks, picked),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero);
    }

    [Theory]
    [MemberData(nameof(SearchRuleCases))]
    public async Task The_notes_list_search_uses_the_shared_rule(string query, string[] expected)
    {
        var vm = BuildVM(SearchRuleRepository(), debounce: TimeSpan.Zero);
        vm.Construct();
        await vm.BindToAsync("nb-reviews");

        vm.SearchTerm = query;

        Assert.Equal(expected, vm.FilteredItems.Select(n => n.Title).ToArray());
        vm.Dispose();
    }

    [Theory]
    [MemberData(nameof(SearchRuleCases))]
    public async Task The_global_search_uses_the_shared_rule(string query, string[] expected)
    {
        var vm = GlobalSearchVM.Builder()
            .Name("global-search")
            .Services(new MessageHub(), new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance))
            .Repository(SearchRuleRepository())
            .PageSize(5)
            .Build();

        vm.SearchTerm = query;
        await vm.RefreshCommand.ExecuteAsync();

        Assert.Equal(expected, vm.Results.Select(n => n.Model.Title).ToArray());
        vm.Dispose();
    }

    [Fact]
    public async Task A_failed_first_load_ends_in_error_with_no_items_and_no_bound_notebook()
    {
        var vm = BuildVM(new UnavailableNotesRepository());
        vm.Construct();

        await vm.BindToAsync("nb-reviews");

        Assert.Equal(AsyncResourceStatus.Error, vm.NotesLoadStatus);
        Assert.Equal("Could not load notes.", vm.NotesStatusText);
        Assert.Null(vm.BoundNotebookId);
        Assert.Empty(vm.FilteredItems);
        vm.Dispose();
    }

    [Fact]
    public async Task A_failed_load_clears_the_items_and_the_bound_notebook()
    {
        var vm = BuildVM(new UnavailableNotesRepository("nb-work"));
        vm.Construct();
        await vm.BindToAsync("nb-reviews");
        Assert.NotEmpty(vm.FilteredItems);

        await vm.BindToAsync("nb-work");

        Assert.Equal(AsyncResourceStatus.Error, vm.NotesLoadStatus);
        Assert.Null(vm.BoundNotebookId);
        Assert.Empty(vm.FilteredItems);

        await vm.BindToAsync("nb-reviews");

        Assert.Equal("nb-reviews", vm.BoundNotebookId);
        Assert.NotEmpty(vm.FilteredItems);
        vm.Dispose();
    }

    [Fact]
    public async Task A_pending_load_shows_the_loading_status_and_text()
    {
        var repo = new HeldFirstLoadRepository();
        var vm = BuildVM(repo);
        vm.Construct();

        var bind = vm.BindToAsync("nb-reviews");
        await repo.FirstLoadStarted;

        Assert.Equal(AsyncResourceStatus.Loading, vm.NotesLoadStatus);
        Assert.Equal("Loading notes…", vm.NotesStatusText);

        repo.ReleaseFirstLoad();
        await bind;

        Assert.Equal(AsyncResourceStatus.Ready, vm.NotesLoadStatus);
        Assert.Equal(string.Empty, vm.NotesStatusText);
        Assert.Equal("nb-reviews", vm.BoundNotebookId);
        vm.Dispose();
    }

    [Fact]
    public async Task Overlapping_binds_only_the_latest_request_commits()
    {
        // Select A, then B, then A again. The first A load is held and resolves last.
        var repo = new HeldFirstLoadRepository();
        var vm = BuildVM(repo);
        vm.Construct();

        var firstA = vm.BindToAsync("nb-reviews");
        await repo.FirstLoadStarted;
        await vm.BindToAsync("nb-work");
        await vm.BindToAsync("nb-reviews");
        repo.ReleaseFirstLoad();
        await firstA;

        Assert.Equal("nb-reviews", vm.BoundNotebookId);
        Assert.NotEmpty(vm.FilteredItems);
        Assert.All(vm.FilteredItems, n => Assert.Equal("nb-reviews", n.Model.NotebookId));
        Assert.Equal(AsyncResourceStatus.Ready, vm.NotesLoadStatus);
        vm.Dispose();
    }

    [Fact]
    public async Task A_bind_that_finds_its_value_already_applied_keeps_the_live_items()
    {
        var (vm, _) = await BuildAndBindAsync("nb-reviews");
        var before = vm.FilteredItems.ToArray();
        using var cancelled = new CancellationTokenSource();
        cancelled.Cancel();

        // A cancelled request starts no load; the resource still holds the applied value.
        await vm.BindToAsync("nb-reviews", cancelled.Token);

        Assert.True(before.SequenceEqual(vm.FilteredItems, ReferenceEqualityComparer.Instance));
        vm.Dispose();
    }

    [Fact]
    public async Task Disposing_while_a_load_is_pending_ends_the_bind_without_items()
    {
        var repo = new HeldFirstLoadRepository();
        var vm = BuildVM(repo);
        vm.Construct();

        var bind = vm.BindToAsync("nb-reviews");
        await repo.FirstLoadStarted;
        vm.Dispose();
        repo.ReleaseFirstLoad();
        await bind;

        Assert.Null(vm.BoundNotebookId);
        Assert.Empty(vm.FilteredItems);
    }

    // Holds the first LoadNotesAsync call until ReleaseFirstLoad. The held call ignores
    // its cancellation token, as a superseded loader may; later calls run at once.
    private sealed class HeldFirstLoadRepository : INoteRepository
    {
        private readonly InMemoryNoteRepository _inner =
            new(SeedData.Build(), loadNotesDelay: TimeSpan.Zero);
        private readonly TaskCompletionSource _firstLoadStarted =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource _release =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private int _loads;

        public Task FirstLoadStarted => _firstLoadStarted.Task;

        public void ReleaseFirstLoad() => _release.TrySetResult();

        public async Task<IReadOnlyList<NoteModel>> LoadNotesAsync(string notebookId, CancellationToken ct = default)
        {
            if (Interlocked.Increment(ref _loads) != 1)
                return await _inner.LoadNotesAsync(notebookId, ct);
            _firstLoadStarted.TrySetResult();
            await _release.Task;
            return await _inner.LoadNotesAsync(notebookId, CancellationToken.None);
        }

        public Task<(IReadOnlyList<NotebookModel> Notebooks, IReadOnlyList<NoteModel> Notes)> LoadAllAsync(CancellationToken ct = default)
            => _inner.LoadAllAsync(ct);
        public Task<NoteSearchPage> SearchNotesAsync(string term, string? token, int pageSize, CancellationToken ct = default)
            => _inner.SearchNotesAsync(term, token, pageSize, ct);
        public Task SaveNoteAsync(NoteModel note, CancellationToken ct = default)
            => _inner.SaveNoteAsync(note, ct);
        public Task DeleteNoteAsync(string id, CancellationToken ct = default)
            => _inner.DeleteNoteAsync(id, ct);
        public Task AddNotebookAsync(NotebookModel notebook, CancellationToken ct = default)
            => _inner.AddNotebookAsync(notebook, ct);
        public Task ExportAsync(IReadOnlyList<NotebookModel> notebooks, IReadOnlyList<NoteModel> notes, string path, CancellationToken ct = default)
            => _inner.ExportAsync(notebooks, notes, path, ct);
    }

    // A note load fails after the loader yields, as an unreachable repository does:
    // every load, or only the loads of failingNotebookId.
    private sealed class UnavailableNotesRepository(string? failingNotebookId = null) : INoteRepository
    {
        private readonly InMemoryNoteRepository _inner =
            new(SeedData.Build(), loadNotesDelay: TimeSpan.Zero);

        public async Task<IReadOnlyList<NoteModel>> LoadNotesAsync(string notebookId, CancellationToken ct = default)
        {
            await Task.Yield();
            if (failingNotebookId is null || notebookId == failingNotebookId)
                throw new IOException("the notes repository is unreachable");
            return await _inner.LoadNotesAsync(notebookId, ct);
        }

        public Task<(IReadOnlyList<NotebookModel> Notebooks, IReadOnlyList<NoteModel> Notes)> LoadAllAsync(CancellationToken ct = default)
            => _inner.LoadAllAsync(ct);
        public Task<NoteSearchPage> SearchNotesAsync(string term, string? token, int pageSize, CancellationToken ct = default)
            => _inner.SearchNotesAsync(term, token, pageSize, ct);
        public Task SaveNoteAsync(NoteModel note, CancellationToken ct = default)
            => _inner.SaveNoteAsync(note, ct);
        public Task DeleteNoteAsync(string id, CancellationToken ct = default)
            => _inner.DeleteNoteAsync(id, ct);
        public Task AddNotebookAsync(NotebookModel notebook, CancellationToken ct = default)
            => _inner.AddNotebookAsync(notebook, ct);
        public Task ExportAsync(IReadOnlyList<NotebookModel> notebooks, IReadOnlyList<NoteModel> notes, string path, CancellationToken ct = default)
            => _inner.ExportAsync(notebooks, notes, path, ct);
    }
}
