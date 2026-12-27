using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.Configuration;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.Entities.Movies;
using MediaBrowser.Controller.Library;
using MediaBrowser.Model.Configuration;
using MediaBrowser.Model.Entities;
using Microsoft.Extensions.Logging.Abstractions;
using NSubstitute;
using NSubstitute.ExceptionExtensions;

namespace Lantern.Server.Tests;

public sealed class QuoteIndexerTests : IDisposable
{
    private readonly TempFolder _folder = new();
    private readonly QuoteIndex _index;
    private readonly ISubtitleReader _reader = Substitute.For<ISubtitleReader>();
    private readonly IMediaSourceManager _sources = Substitute.For<IMediaSourceManager>();
    private readonly QuoteIndexer _indexer;
    private readonly Movie _movie;

    public QuoteIndexerTests()
    {
        _index = new QuoteIndex(Path.Combine(_folder.Path, "quotes.db"));
        var configuration = Substitute.For<IServerConfigurationManager>();
        configuration.Configuration.Returns(new ServerConfiguration());
        _indexer = new QuoteIndexer(_index, _reader, _sources, configuration, NullLogger<QuoteIndexer>.Instance);
        var path = Path.Combine(_folder.Path, "film.mkv");
        File.WriteAllText(path, string.Empty);
        _movie = new Movie { Id = Guid.NewGuid(), Name = "Film", Path = path, DateModified = new DateTime(2024, 1, 1) };
        SetTracks(Embedded(1, "fre"), Embedded(2, "eng"));
        Extract(0).Returns([new SubtitleCue(1, 2, "Bonjour")]);
        Extract(1).Returns([new SubtitleCue(1, 2, "Hello")]);
    }

    public void Dispose() => _folder.Dispose();

    private static MediaStream Embedded(int index, string language) =>
        new() { Type = MediaStreamType.Subtitle, Index = index, Codec = "subrip", Language = language };

    private void SetTracks(params MediaStream[] tracks) => _sources.GetMediaStreams(_movie.Id).Returns(tracks);

    private Task<IReadOnlyList<SubtitleCue>> Extract(int index) =>
        _reader.ExtractAsync(_movie.Path, index, Arg.Any<TimeSpan>(), Arg.Any<CancellationToken>());

    private Task<IndexOutcome> Run() => _indexer.IndexAsync(_movie, CancellationToken.None);

    [Fact]
    public async Task SkipsUnchangedItems()
    {
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("fre", _index.GetState(_movie.Id)!.Value.Language);
        Assert.Equal(IndexOutcome.Unchanged, await Run());

        _movie.DateModified = _movie.DateModified.AddDays(1);
        Assert.Equal(IndexOutcome.Indexed, await Run());
    }

    [Fact]
    public async Task ReindexesWhenASubtitleFileIsAdded()
    {
        SetTracks();
        Assert.Equal(IndexOutcome.NoSubtitles, await Run());
        Assert.Equal(IndexOutcome.Unchanged, await Run());

        var srt = Path.Combine(_folder.Path, "film.fr.srt");
        File.WriteAllText(srt, string.Empty);
        SetTracks(new MediaStream { Type = MediaStreamType.Subtitle, Index = 0, Codec = "srt", IsExternal = true, Path = srt });
        _reader.ReadFileAsync(srt, Arg.Any<CancellationToken>()).Returns([new SubtitleCue(1, 2, "Ajouté")]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal((1, 1), _index.Count());
    }

    [Fact]
    public async Task FallsBackAndRetriesTheBestTrackLater()
    {
        Extract(0).ThrowsAsync(new TimeoutException());
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("eng", _index.GetState(_movie.Id)!.Value.Language);

        Extract(0).Returns([new SubtitleCue(1, 2, "Bonjour")]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("fre", _index.GetState(_movie.Id)!.Value.Language);
        Assert.Equal(IndexOutcome.Unchanged, await Run());
    }

    [Fact]
    public async Task KeepsTheIndexWhenTheDiskIsMissing()
    {
        await Run();
        File.Delete(_movie.Path);
        _movie.DateModified = _movie.DateModified.AddDays(1);
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal((1, 1), _index.Count());
    }

    [Fact]
    public async Task TaskReportsProgressRemovesMissingItemsAndCanBeCancelled()
    {
        _index.Replace(Guid.NewGuid(), new IndexedState(1, "s", "fre"), [new SubtitleCue(1, 2, "Supprimé")]);
        var library = Substitute.For<ILibraryManager>();
        library.GetItemIds(Arg.Any<InternalItemsQuery>()).Returns([_movie.Id]);
        library.GetItemById(_movie.Id).Returns(_movie);
        var task = new IndexSubtitlesTask(library, _index, _indexer, NullLogger<IndexSubtitlesTask>.Instance);
        var progress = Substitute.For<IProgress<double>>();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => task.ExecuteAsync(progress, new CancellationToken(true)));
        Assert.Equal((1, 1), _index.Count());

        await task.ExecuteAsync(progress, CancellationToken.None);
        progress.Received().Report(100);
        var hit = Assert.Single(_index.Search("bonjour", 5, _ => true, CancellationToken.None));
        Assert.Equal(_movie.Id, hit.ItemId);
        Assert.Equal((1, 1), _index.Count());
    }
}
