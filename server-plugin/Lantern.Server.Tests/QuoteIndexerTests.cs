using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.Configuration;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.Entities.Movies;
using MediaBrowser.Controller.IO;
using MediaBrowser.Controller.Library;
using MediaBrowser.Model.Configuration;
using MediaBrowser.Model.Entities;
using Microsoft.Extensions.Logging.Abstractions;
using NSubstitute;
using NSubstitute.ExceptionExtensions;

namespace Lantern.Server.Tests;

public sealed class QuoteIndexerTests : IDisposable
{
    private static readonly SubtitleCue[] _french = [new(1, 2, "Bonjour")];
    private static readonly SubtitleCue[] _english = [new(1, 2, "Hello")];

    private readonly TempFolder _folder = new();
    private readonly QuoteIndex _index;
    private readonly ISubtitleReader _reader = Substitute.For<ISubtitleReader>();
    private readonly IMediaSourceManager _sources = Substitute.For<IMediaSourceManager>();
    private readonly IPathManager _paths = Substitute.For<IPathManager>();
    private readonly FakePlayback _playback = new();
    private readonly QuoteIndexer _indexer;
    private readonly Movie _movie;

    public QuoteIndexerTests()
    {
        _index = new QuoteIndex(Path.Combine(_folder.Path, "quotes.db"));
        var configuration = Substitute.For<IServerConfigurationManager>();
        configuration.Configuration.Returns(new ServerConfiguration());
        _indexer = new QuoteIndexer(
            _index, _reader, new SubtitleCache(_paths), _playback.Monitor, _sources, configuration, NullLogger<QuoteIndexer>.Instance);
        var path = Path.Combine(_folder.Path, "film.mkv");
        File.WriteAllText(path, string.Empty);
        _movie = new Movie { Id = Guid.NewGuid(), Name = "Film", Path = path, DateModified = new DateTime(2024, 1, 1) };
        SetTracks(Embedded(1, "fre"), Embedded(2, "eng"));
        _paths.GetSubtitlePath(default!, default, default!).ReturnsForAnyArgs((string?)null);
        Extract(0, 1).Returns([_french, _english]);
    }

    public void Dispose() => _folder.Dispose();

    private static MediaStream Embedded(int index, string language) =>
        new() { Type = MediaStreamType.Subtitle, Index = index, Codec = "subrip", Language = language };

    private void SetTracks(params MediaStream[] tracks) => _sources.GetMediaStreams(_movie.Id).Returns(tracks);

    private Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>> Extract(params int[] indexes) => _reader.ExtractAsync(
        _movie.Path,
        Arg.Is<IReadOnlyList<int>>(asked => asked.SequenceEqual(indexes)),
        Arg.Any<ExtractionLimits>(),
        Arg.Any<CancellationToken>());

    private int Extractions() => _reader.ReceivedCalls().Count(call => call.GetMethodInfo().Name == nameof(ISubtitleReader.ExtractAsync));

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
    public async Task ReadsTheVideoOnceForAllTheTracks()
    {
        SetTracks(Embedded(1, "fre"), Embedded(2, "eng"), Embedded(3, "ger"), Embedded(4, "spa"));
        Extract(0, 1, 2).Returns([[], [], [new SubtitleCue(1, 2, "Hallo")]]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("ger", _index.GetState(_movie.Id)!.Value.Language);
        Assert.Equal(1, Extractions());
        Assert.Equal(IndexOutcome.Unchanged, await Run());

        await _reader.Received().ExtractAsync(
            Arg.Any<string>(),
            Arg.Any<IReadOnlyList<int>>(),
            new ExtractionLimits(TimeSpan.FromMinutes(10), 30_000_000, PauseDuringPlayback: true),
            Arg.Any<CancellationToken>());
    }

    [Fact]
    public async Task DoesNotReadASlowVideoAgain()
    {
        Extract(0, 1).ThrowsAsync(new TimeoutException());
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal(1, Extractions());
    }

    [Fact]
    public async Task FallsBackAndRetriesTheBestTrackLater()
    {
        // The combined extraction failed on content, then the French track alone on the disk
        Extract(0, 1).ThrowsAsync(new InvalidDataException("no decoder"));
        Extract(0).ThrowsAsync(new IOException("Input/output error"));
        Extract(1).Returns([_english]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("eng", _index.GetState(_movie.Id)!.Value.Language);

        Extract(0, 1).Returns([_french, _english]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("fre", _index.GetState(_movie.Id)!.Value.Language);
        Assert.Equal(IndexOutcome.Unchanged, await Run());
    }

    [Fact]
    public async Task DoesNotExtractBrokenTracksAgainUntilTheItemChanges()
    {
        Extract(0, 1).ThrowsAsync(new InvalidDataException("corrupt"));
        Extract(0).ThrowsAsync(new InvalidDataException("corrupt"));
        Extract(1).ThrowsAsync(new InvalidDataException("corrupt"));
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal(3, Extractions());
        Assert.Equal(IndexOutcome.Unchanged, await Run());
        Assert.Equal(3, Extractions());

        _movie.DateModified = _movie.DateModified.AddDays(1);
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal(6, Extractions());

        SetTracks(Embedded(1, "fre"), Embedded(2, "ger"));
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal(9, Extractions());
    }

    [Fact]
    public async Task KeepsTheFallbackWhenTheBestTrackIsBroken()
    {
        Extract(0, 1).ThrowsAsync(new InvalidDataException("corrupt"));
        Extract(0).ThrowsAsync(new InvalidDataException("corrupt"));
        Extract(1).Returns([_english]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal("eng", _index.GetState(_movie.Id)!.Value.Language);
        Assert.Equal(IndexOutcome.Unchanged, await Run());
        Assert.Equal(3, Extractions());
    }

    public static TheoryData<Exception> TransientFailures =>
        new() { new FileNotFoundException(), new DirectoryNotFoundException(), new IOException(), new TimeoutException() };

    [Theory]
    [MemberData(nameof(TransientFailures))]
    public async Task TriesAgainAfterATransientFailure(Exception failure)
    {
        Extract(0, 1).ThrowsAsync(failure);
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Null(_index.GetState(_movie.Id));
        Assert.Equal(IndexOutcome.Failed, await Run());
        Assert.Equal(2, Extractions());
    }

    [Theory]
    [MemberData(nameof(TransientFailures))]
    public async Task TriesTheBestTrackAgainAfterATransientFailure(Exception failure)
    {
        var srt = Path.Combine(_folder.Path, "film.fr.srt");
        File.WriteAllText(srt, string.Empty);
        SetTracks(
            new MediaStream { Type = MediaStreamType.Subtitle, Index = 0, Codec = "srt", Language = "fre", IsExternal = true, Path = srt },
            Embedded(1, "eng"));
        _reader.ReadFileAsync(srt, Arg.Any<CancellationToken>()).ThrowsAsync(failure);
        Extract(0).Returns([_english]);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.EndsWith("|retry", _index.GetState(_movie.Id)!.Value.Signature);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        await _reader.Received(2).ReadFileAsync(srt, Arg.Any<CancellationToken>());
    }

    [Fact]
    public async Task UsesTheTracksJellyfinAlreadyExtracted()
    {
        var cached = Path.Combine(_folder.Path, "1.srt");
        _paths.GetSubtitlePath(_movie.Id.ToString("N"), 1, ".srt").Returns(cached);
        File.WriteAllText(cached, "1\n00:00:01,000 --> 00:00:02,000\nEn cache\n");
        var video = new FileInfo(_movie.Path);

        // Left by another version of the video, or by an extraction that did not finish
        File.WriteAllText(cached + ".meta", $"{video.Length + 1}:{video.LastWriteTimeUtc.Ticks}");
        await Run();
        Assert.Equal(1, Extractions());
        File.Delete(cached + ".meta");
        _movie.DateModified = _movie.DateModified.AddDays(1);
        await Run();
        Assert.Equal(2, Extractions());

        File.WriteAllText(cached + ".meta", $"{video.Length}:{video.LastWriteTimeUtc.Ticks}");
        _movie.DateModified = _movie.DateModified.AddDays(1);
        Assert.Equal(IndexOutcome.Indexed, await Run());
        Assert.Equal(2, Extractions());
        Assert.Single(_index.Search("en cache", 5, _ => true, CancellationToken.None));
    }

    [Fact]
    public async Task WaitsForTheEndOfPlayback()
    {
        _playback.Play();
        using var cancelled = new CancellationTokenSource(100);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => _indexer.IndexAsync(_movie, cancelled.Token));

        var run = Run();
        await Task.Delay(200);
        Assert.False(run.IsCompleted);
        Assert.Equal(0, Extractions());

        _playback.Stop();
        Assert.Equal(IndexOutcome.Indexed, await run.WaitAsync(TimeSpan.FromSeconds(10)));

        // Nothing to read: no reason to wait
        _playback.Play();
        Assert.Equal(IndexOutcome.Unchanged, await Run().WaitAsync(TimeSpan.FromSeconds(10)));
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
