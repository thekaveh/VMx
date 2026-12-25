using System.Reactive.Concurrency;
using Avalonia.Controls;
using Avalonia.Headless.XUnit;
using Avalonia.Threading;
using Avalonia.VisualTree;
using NotesShowcase.Models;
using NotesShowcase.ViewModels;
using NotesShowcase.Views;
using VMx.Services;
using Xunit;

namespace NotesShowcase.Tests.Views;

/// <summary>
/// The views show a derived value again after it changes, because the view-model
/// raises PropertyChanged for the property that XAML binds (ADR-0448).
/// </summary>
public sealed class DerivedValueBindingHeadlessTests
{
    [AvaloniaFact]
    public async Task Status_bar_and_page_label_follow_the_view_models()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var repository = new InMemoryNoteRepository(
            SeedData.Build(),
            loadAllDelay: TimeSpan.Zero,
            loadNotesDelay: TimeSpan.Zero,
            saveNoteDelay: TimeSpan.Zero);
        var notes = NotesViewVM.Builder()
            .Name("notes").Services(hub, dispatcher).Repository(repository).PageSize(5).Build();
        var notebooks = NotebooksRootVM.Builder()
            .Name("notebooks").Services(hub, dispatcher).Repository(repository).Build();
        var form = NoteFormVM.Builder()
            .Name("form").Services(hub, dispatcher).Repository(repository).Build();
        var bar = StatusBarVM.Builder()
            .Name("status").Services(hub, dispatcher)
            .NotesView(notes).Notebooks(notebooks).NoteForm(form).Build();
        notes.Construct();
        bar.Construct();
        var window = new Window
        {
            Content = new StackPanel
            {
                Children =
                {
                    new StatusBarView { DataContext = bar },
                    new NotesListView { DataContext = notes },
                },
            },
        };
        window.Show();
        try
        {
            Assert.Contains("0 notes", Texts(window));

            await notes.BindToAsync("nb-reviews");
            Assert.Contains("7 notes", Texts(window));
            Assert.Contains(bar.StarredText.Value, Texts(window));
            Assert.Contains("Page 1 of 2", Texts(window));

            notes.MoveToNextPage();
            Assert.Contains("Page 2 of 2", Texts(window));
        }
        finally
        {
            window.Close();
            bar.Dispose();
            notes.Dispose();
        }
    }

    [AvaloniaFact]
    public void Action_bar_follows_the_focused_view_model()
    {
        object? focused = null;
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var actions = CapabilityActionsVM.Builder()
            .Name("actions").Services(hub, dispatcher).FocusedGetter(() => focused).Build();
        actions.Construct();
        var notebook = NotebookVM.Builder()
            .Name("notebook").Services(hub, dispatcher).Model(new NotebookModel("nb", "Work", null)).Build();
        notebook.Construct();
        var window = new Window { Content = new CapabilityActionsView { DataContext = actions } };
        window.Show();
        try
        {
            Assert.DoesNotContain("Expand", ButtonLabels(window));

            focused = notebook;
            actions.RecomputeActions();

            Assert.Contains("Expand", ButtonLabels(window));
        }
        finally
        {
            window.Close();
            actions.Dispose();
        }
    }

    private static List<string?> Texts(Window window)
    {
        Dispatcher.UIThread.RunJobs();
        return window.GetVisualDescendants().OfType<TextBlock>().Select(block => block.Text).ToList();
    }

    private static List<object?> ButtonLabels(Window window)
    {
        Dispatcher.UIThread.RunJobs();
        return window.GetVisualDescendants().OfType<Button>().Select(button => button.Content).ToList();
    }
}
