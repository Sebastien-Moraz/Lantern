using System.Diagnostics;
using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.Configuration;
using MediaBrowser.Controller.Entities.Movies;
using MediaBrowser.Controller.IO;
using MediaBrowser.Controller.Library;
using MediaBrowser.Controller.MediaEncoding;
using MediaBrowser.Model.Configuration;
using MediaBrowser.Model.Entities;
using Microsoft.Extensions.Logging.Abstractions;
using NSubstitute;

namespace Lantern.Server.Tests;

public sealed class SubtitleReaderTests : IDisposable
{
    private readonly TempFolder _folder = new();

    public void Dispose() => _folder.Dispose();

    private static readonly ExtractionLimits _limits = new(TimeSpan.FromSeconds(30), 0, PauseDuringPlayback: true);

    private static SubtitleReader Reader(string encoder)
    {
        var mediaEncoder = Substitute.For<IMediaEncoder>();
        mediaEncoder.EncoderPath.Returns(encoder);
        return new SubtitleReader(mediaEncoder, new FakePlayback().Monitor, NullLogger<SubtitleReader>.Instance);
    }

    [FfmpegFact]
    public async Task ExtractsSeveralTracksAtOnce()
    {
        var french = Path.Combine(_folder.Path, "fr.srt");
        var late = Path.Combine(_folder.Path, "late.srt");
        var video = Path.Combine(_folder.Path, "L'été: \"film\".mkv");
        await File.WriteAllTextAsync(french, "1\n00:00:01,000 --> 00:00:02,500\n<i>Je suis</i>\nton père\n");
        await File.WriteAllTextAsync(late, "1\n00:00:08,000 --> 00:00:09,000\nCut\n");
        // -t leaves the second track empty
        string[] arguments =
        [
            "-v", "error", "-f", "lavfi", "-i", "anullsrc=d=3", "-i", french, "-i", late,
            "-map", "0", "-map", "1", "-map", "2", "-map", "1", "-c:s", "ass", "-c:s:2", "srt", "-t", "3", "file:" + video,
        ];
        using (var process = Process.Start("ffmpeg", arguments))
        {
            await process.WaitForExitAsync();
            Assert.Equal(0, process.ExitCode);
        }

        var cue = new SubtitleCue(10000000, 25000000, "Je suis ton père");
        var tracks = await Reader("ffmpeg").ExtractAsync(video, [3, 2, 1], _limits, CancellationToken.None);
        Assert.Equal([[cue], [], [cue]], tracks);
        await Assert.ThrowsAsync<InvalidDataException>(
            () => Reader("ffmpeg").ExtractAsync(video, [1, 7], _limits, CancellationToken.None));
    }

    [Fact]
    public async Task RunsOneCommandAndCleansUp()
    {
        var log = Path.Combine(_folder.Path, "log");
        // The outputs are the arguments that follow "srt"
        var reader = Reader(_folder.Script($$"""
            echo "$@" >> '{{log}}'
            for a in "$@"; do
              [ "$last" = srt ] && printf '1\n00:00:01,000 --> 00:00:02,000\n%s\n' "${a##*/}" > "${a#file:}"
              last=$a
            done
            """));
        var tracks = await reader.ExtractAsync("/a b.mkv", [4, 2], _limits, CancellationToken.None);
        Assert.Equal(["0.srt", "1.srt"], tracks.Select(cues => Assert.Single(cues).Text));

        var line = Assert.Single(await File.ReadAllLinesAsync(log));
        var output = line.Split("file:")[2].Split(' ')[0];
        Assert.False(Directory.Exists(Path.GetDirectoryName(output)));
        Assert.Equal(
            [
                "-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file,crypto,data", "-i", "file:/a b.mkv",
                "-map", "0:4", "-fs", "33554433", "-f", "srt", "file:/t/0", "-map", "0:2", "-fs", "33554433", "-f", "srt", "file:/t/1",
            ],
            SubtitleReader.Arguments("/a b.mkv", [4, 2], ["/t/0", "/t/1"]));
    }

    [Fact]
    public async Task IndexesTheGoodTrackWhenAnotherMakesFfmpegFail()
    {
        // Fails after writing the first output when it is given two tracks
        var log = Path.Combine(_folder.Path, "log");
        var reader = Reader(_folder.Script($$"""
            echo run >> '{{log}}'
            maps=0; first=
            for a in "$@"; do
              [ "$a" = -map ] && maps=$((maps + 1))
              [ "$last" = srt ] && [ -z "$first" ] && first=${a#file:}
              last=$a
            done
            printf '1\n00:00:01,000 --> 00:00:02,000\nBonjour\n' > "$first"
            [ $maps = 1 ] || { echo 'Decode error rate 1 exceeds maximum' >&2; exit 69; }
            """));
        await IndexTwoTracks(reader, Path.Combine(_folder.Path, "film.mkv"));
        Assert.Equal(2, File.ReadAllLines(log).Length);
    }

    [FfmpegFact]
    public async Task IndexesTheGoodTrackNextToOneThatIsNotUtf8()
    {
        var french = Path.Combine(_folder.Path, "fr.srt");
        var russian = Path.Combine(_folder.Path, "ru.srt");
        var video = Path.Combine(_folder.Path, "film.mkv");
        await File.WriteAllTextAsync(french, "1\n00:00:01,000 --> 00:00:02,000\nBonjour\n");
        await File.WriteAllBytesAsync(
            russian,
            [.. "1\n00:00:01,000 --> 00:00:02,000\n"u8, 0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2, (byte)'\n']); // Windows-1251
        string[] arguments = ["-v", "error", "-i", french, "-i", russian, "-map", "0", "-map", "1", "-c", "copy", video];
        using (var process = Process.Start("ffmpeg", arguments))
        {
            await process.WaitForExitAsync();
            Assert.Equal(0, process.ExitCode);
        }

        var reader = Reader("ffmpeg");
        await Assert.ThrowsAsync<InvalidDataException>(() => reader.ExtractAsync(video, [0, 1], _limits, CancellationToken.None));
        await IndexTwoTracks(reader, video);
    }

    /// <summary>Indexes a video whose French track is good, and checks that the next run leaves it alone.</summary>
    private async Task IndexTwoTracks(SubtitleReader reader, string video)
    {
        if (!File.Exists(video))
        {
            await File.WriteAllTextAsync(video, string.Empty);
        }

        var movie = new Movie { Id = Guid.NewGuid(), Path = video, DateModified = new DateTime(2024, 1, 1) };
        var sources = Substitute.For<IMediaSourceManager>();
        sources.GetMediaStreams(movie.Id).Returns(
        [
            new MediaStream { Type = MediaStreamType.Subtitle, Index = 0, Codec = "subrip", Language = "fre" },
            new MediaStream { Type = MediaStreamType.Subtitle, Index = 1, Codec = "subrip", Language = "rus" },
        ]);
        var paths = Substitute.For<IPathManager>();
        paths.GetSubtitlePath(default!, default, default!).ReturnsForAnyArgs((string?)null);
        var configuration = Substitute.For<IServerConfigurationManager>();
        configuration.Configuration.Returns(new ServerConfiguration());
        var index = new QuoteIndex(Path.Combine(_folder.Path, "quotes.db"));
        var indexer = new QuoteIndexer(
            index, reader, new SubtitleCache(paths), new FakePlayback().Monitor, sources, configuration, NullLogger<QuoteIndexer>.Instance);

        Assert.Equal(IndexOutcome.Indexed, await indexer.IndexAsync(movie, CancellationToken.None));
        Assert.Equal("fre", index.GetState(movie.Id)!.Value.Language);
        Assert.Single(index.Search("bonjour", 5, _ => true, CancellationToken.None));
        Assert.Equal(IndexOutcome.Unchanged, await indexer.IndexAsync(movie, CancellationToken.None));
    }

    [Theory]
    [InlineData(1, "Invalid data found when processing input", false)]
    [InlineData(139, "", false)]
    [InlineData(1, "av_interleaved_write_frame(): No space left on device", true)]
    [InlineData(251, "file:/a.mkv: Input/output error", true)]
    [InlineData(127, "ffmpeg: not found", true)]
    [InlineData(137, "", true)]
    public async Task TellsBrokenContentFromATroubledMachine(int exitCode, string error, bool transient)
    {
        var reader = Reader(_folder.Script($"echo '{error}' >&2; exit {exitCode}"));
        var thrown = await Assert.ThrowsAnyAsync<Exception>(() => reader.ExtractAsync("/x", [0], _limits, CancellationToken.None));
        Assert.IsType(transient ? typeof(IOException) : typeof(InvalidDataException), thrown);
    }

    [Fact]
    public async Task RefusesSubtitleFilesThatAreTooLarge()
    {
        var large = Path.Combine(_folder.Path, "large.srt");
        using (var file = File.Create(large))
        {
            file.SetLength(SubtitleReader.MaxFileSize + 1);
        }

        var reader = Reader(_folder.Script($$"""
            for a in "$@"; do
              [ "$last" = srt ] && cp '{{large}}' "${a#file:}"
              last=$a
            done
            """));
        await Assert.ThrowsAsync<InvalidDataException>(() => reader.ReadFileAsync(large, CancellationToken.None));
        await Assert.ThrowsAsync<InvalidDataException>(() => reader.ExtractAsync("/x", [0], _limits, CancellationToken.None));

        var movie = new Movie { Id = Guid.NewGuid(), Path = Path.Combine(_folder.Path, "film.mkv") };
        await File.WriteAllTextAsync(movie.Path, "video");
        var video = new FileInfo(movie.Path);
        await File.WriteAllTextAsync(large + ".meta", $"{video.Length}:{video.LastWriteTimeUtc.Ticks}");
        var paths = Substitute.For<IPathManager>();
        paths.GetSubtitlePath(default!, default, default!).ReturnsForAnyArgs(large);
        var track = new MediaStream { Type = MediaStreamType.Subtitle, Index = 0, Codec = "subrip" };
        await Assert.ThrowsAsync<InvalidDataException>(() => new SubtitleCache(paths).ReadAsync(movie, track, CancellationToken.None));
    }

    [Fact]
    public async Task StopsASlowExtraction()
    {
        var reader = Reader(_folder.Script("exec sleep 30"));
        var watch = Stopwatch.StartNew();
        await Assert.ThrowsAsync<TimeoutException>(
            () => reader.ExtractAsync("/x", [0], _limits with { Timeout = TimeSpan.FromMilliseconds(300) }, CancellationToken.None));

        using var cancelled = new CancellationTokenSource(300);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => reader.ExtractAsync("/x", [0], _limits, cancelled.Token));
        Assert.True(watch.Elapsed < TimeSpan.FromSeconds(15));
    }
}
