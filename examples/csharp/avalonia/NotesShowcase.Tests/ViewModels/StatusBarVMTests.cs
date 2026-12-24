using System.Reactive.Concurrency;
using System.Reactive.Linq;
using NotesShowcase.Models;
using NotesShowcase.ViewModels;
using VMx.Components;
using VMx.Messages;
using VMx.Services;
using Xunit;

namespace NotesShowcase.Tests.ViewModels;

public sealed class StatusBarVMTests
{
    private static (StatusBarVM bar, NotesViewVM notes, NotebooksRootVM nbs, NoteFormVM form,
                    InMemoryNoteRepository repo) Build()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var repo = new InMemoryNoteRepository(
            SeedData.Build(),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero,
            saveNoteDelay: TimeSpan.Zero);
        var notes = NotesViewVM.Builder()
            .Name("notes").Services(hub, dispatcher).Repository(repo).PageSize(5).Build();
        var nbs = NotebooksRootVM.Builder()
            .Name("nbs").Services(hub, dispatcher).Repository(repo).Build();
        var form = NoteFormVM.Builder()
            .Name("form").Services(hub, dispatcher).Repository(repo).Build();
        var bar = StatusBarVM.Builder()
            .Name("status").Services(hub, dispatcher)
            .NotesView(notes).Notebooks(nbs).NoteForm(form).Build();
        notes.Construct();
        nbs.Construct();
        form.Construct();
        bar.Construct();
        return (bar, notes, nbs, form, repo);
    }

    [Fact]
    public async Task NoteCountText_recomputes_when_NotesView_emits_PropertyChanged()
    {
        var (bar, notes, _, _, _) = Build();
        var initial = bar.NoteCountText.Value;
        await notes.BindToAsync("nb-reviews");
        Assert.NotEqual(initial, bar.NoteCountText.Value);
        Assert.Contains("notes", bar.NoteCountText.Value); // "7 notes"
    }

    [Fact]
    public async Task StarredText_reflects_starred_count_in_current_filter()
    {
        var (bar, notes, _, _, _) = Build();
        await notes.BindToAsync("nb-reviews");
        // 2 starred in nb-reviews per SeedData.
        Assert.Equal("2 starred", bar.StarredText.Value);
    }

    [Fact]
    public void EditingText_says_no_selection_until_form_is_bound()
    {
        var (bar, _, _, form, _) = Build();
        Assert.Equal("No selection", bar.EditingText.Value);
        form.BindTo(new NoteModel(
            "n1", "nb-reviews", "Title", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow));
        Assert.Contains("Editing:", bar.EditingText.Value);
        Assert.Contains("Title", bar.EditingText.Value);
    }

    [Fact]
    public void EditingText_dirty_marker_appears_on_mutation()
    {
        var (bar, _, _, form, _) = Build();
        form.BindTo(new NoteModel(
            "n1", "nb-reviews", "Title", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow));
        Assert.DoesNotContain(" *", bar.EditingText.Value);
        form.Draft = form.Draft with { Title = "Title v2" };
        Assert.Contains(" *", bar.EditingText.Value);
    }

    [Fact]
    public async Task Equality_guard_no_duplicate_DerivedProperty_emissions_for_same_value()
    {
        var (bar, notes, _, _, _) = Build();
        await notes.BindToAsync("nb-reviews");
        var emits = 0;
        using var sub = bar.NoteCountText.ValueChanged.Subscribe(_ => emits++);
        // Triggering RecomputeFiltered with the same predicate => same count => no emission.
        notes.Filter = null;
        notes.Filter = null;
        notes.ShowStarredOnly = false;
        Assert.Equal(0, emits);
    }

    // ── Derived values on the view-model INPC surface ─────────────────────

    [Fact]
    public async Task Value_properties_raise_PropertyChanged_on_recompute()
    {
        var (bar, notes, _, _, _) = Build();
        var observed = new List<string?>();
        bar.PropertyChanged += (_, e) => observed.Add(e.PropertyName);

        await notes.BindToAsync("nb-reviews");

        Assert.Contains(nameof(StatusBarVM.NoteCountTextValue), observed);
        Assert.Contains(nameof(StatusBarVM.StarredTextValue), observed);
        Assert.Equal(bar.NoteCountText.Value, bar.NoteCountTextValue);
        Assert.Equal(bar.StarredText.Value, bar.StarredTextValue);
    }

    [Fact]
    public void EditingTextValue_raises_PropertyChanged_when_form_draft_mutates()
    {
        var (bar, _, _, form, _) = Build();
        var observed = new List<string?>();
        bar.PropertyChanged += (_, e) => observed.Add(e.PropertyName);

        form.BindTo(new NoteModel(
            "n1", "nb-reviews", "Hello", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow));
        form.Title = "World";

        Assert.Contains(nameof(StatusBarVM.EditingTextValue), observed);
        Assert.Equal("Editing: World *", bar.EditingTextValue);
    }

    [Fact]
    public void Value_properties_are_set_before_the_first_recompute()
    {
        var (bar, _, _, _, _) = Build();

        Assert.Equal(bar.NoteCountText.Value, bar.NoteCountTextValue);
        Assert.Equal(bar.StarredText.Value, bar.StarredTextValue);
        Assert.Equal(bar.EditingText.Value, bar.EditingTextValue);
    }

    [Fact]
    public async Task Value_properties_send_no_hub_message()
    {
        var (bar, notes, _, _, _) = Build();
        var sent = new List<string>();
        using var subscription = bar.Hub.Messages
            .OfType<PropertyChangedMessage<IComponentVM>>()
            .Where(message => ReferenceEquals(message.Sender, bar))
            .Subscribe(message => sent.Add(message.PropertyName));

        await notes.BindToAsync("nb-reviews");

        Assert.Empty(sent);
    }
}
