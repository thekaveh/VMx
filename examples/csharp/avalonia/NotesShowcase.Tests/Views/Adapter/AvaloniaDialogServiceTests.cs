using NotesShowcase.Views.Adapter;
using VMx.Dialogs;
using Xunit;

namespace NotesShowcase.Tests.Views.Adapter;

public sealed class AvaloniaDialogServiceTests
{
    [Fact]
    public void A_filter_passes_its_patterns_to_the_file_picker()
    {
        var types = AvaloniaDialogService.ToFileTypes(new FileFilter("Images", ["*.png", "*.tar.gz"]));

        var type = Assert.Single(types!);
        Assert.Equal("Images", type.Name);
        Assert.Equal(["*.png", "*.tar.gz"], type.Patterns!);
    }

    [Fact]
    public void No_filter_and_an_empty_list_both_show_all_files()
    {
        Assert.Null(AvaloniaDialogService.ToFileTypes(null));
        Assert.Null(AvaloniaDialogService.ToFileTypes(new FileFilter("All files", [])));
    }
}
