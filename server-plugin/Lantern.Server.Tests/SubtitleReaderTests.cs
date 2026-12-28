using System.Diagnostics;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.MediaEncoding;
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
        await Assert.ThrowsAsync<TracksRefusedException>(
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
            ["-nostdin", "-y", "-v", "error", "-i", "file:/a b.mkv", "-map", "0:4", "-f", "srt", "file:/t/0", "-map", "0:2", "-f", "srt", "file:/t/1"],
            SubtitleReader.Arguments("/a b.mkv", [4, 2], ["/t/0", "/t/1"]));
    }

    [Fact]
    public async Task TellsADamagedVideoFromARefusedTrack()
    {
        var damaged = Reader(_folder.Script("for a in \"$@\"; do :; done; echo line > \"${a#file:}\"; echo broken >&2; exit 1"));
        var error = await Assert.ThrowsAsync<InvalidDataException>(
            () => damaged.ExtractAsync("/x", [0, 1], _limits, CancellationToken.None));
        Assert.Contains("broken", error.Message, StringComparison.Ordinal);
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
