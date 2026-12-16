using System.Reflection;
using NotesShowcase.ViewModels;
using Xunit;

namespace NotesShowcase.Tests.ViewModels;

/// <summary>
/// The flagship view-models read the dispatcher through the inherited
/// <c>ComponentVMBase.Dispatcher</c> property. None of them keeps a field of its
/// own that holds the same dispatcher (#2295, #1597). <c>WorkspaceVM</c> is not a
/// <c>ComponentVMBase</c> and keeps its field, so it is not listed here.
/// </summary>
public sealed class FlagshipDispatcherTests
{
    public static TheoryData<Type> FlagshipViewModels => new()
    {
        typeof(GlobalSearchVM),
        typeof(NoteFormVM),
        typeof(NotebooksRootVM),
        typeof(NotesViewVM),
        typeof(NotificationsVM),
    };

    [Theory]
    [MemberData(nameof(FlagshipViewModels))]
    public void Flagship_Declares_No_Dispatcher_Field_Of_Its_Own(Type viewModel)
    {
        var field = viewModel.GetField(
            "_dispatcher",
            BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public
                | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);

        Assert.Null(field);
    }
}
