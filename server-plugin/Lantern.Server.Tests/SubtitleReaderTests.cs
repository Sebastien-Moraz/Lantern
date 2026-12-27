using System.Diagnostics;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.MediaEncoding;
using NSubstitute;

namespace Lantern.Server.Tests;

public sealed class SubtitleReaderTests : IDisposable
{
    private readonly TempFolder _folder = new();

    public void Dispose() => _folder.Dispose();

    private static SubtitleReader Reader(string encoder)
    {
        var mediaEncoder = Substitute.For<IMediaEncoder>();
        mediaEncoder.EncoderPath.Returns(encoder);
        return new SubtitleReader(mediaEncoder);
    }

    private string Script(string body)
    {
        var path = Path.Combine(_folder.Path, "ffmpeg.sh");
        File.WriteAllText(path, "#!/bin/sh\n" + body + "\n");
        File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        return path;
    }

    [FfmpegFact]
    public async Task ExtractsAnEmbeddedTrack()
    {
        var srt = Path.Combine(_folder.Path, "in.srt");
        var video = Path.Combine(_folder.Path, "L'été: \"film\".mkv");
        await File.WriteAllTextAsync(srt, "1\n00:00:01,000 --> 00:00:02,500\n<i>Je suis</i>\nton père\n");
        string[] arguments =
        [
            "-v", "error", "-f", "lavfi", "-i", "anullsrc=d=3", "-i", srt,
            "-map", "0", "-map", "1", "-c:s", "ass", "file:" + video,
        ];
        using (var process = Process.Start("ffmpeg", arguments))
        {
            await process.WaitForExitAsync();
            Assert.Equal(0, process.ExitCode);
        }

        var cues = await Reader("ffmpeg").ExtractAsync(video, 1, TimeSpan.FromSeconds(30), CancellationToken.None);
        Assert.Equal([new SubtitleCue(10000000, 25000000, "Je suis ton père")], cues);
        await Assert.ThrowsAsync<InvalidDataException>(
            () => Reader("ffmpeg").ExtractAsync(video, 7, TimeSpan.FromSeconds(30), CancellationToken.None));
    }

    [Fact]
    public async Task StopsASlowExtraction()
    {
        var reader = Reader(Script("exec sleep 30"));
        var watch = Stopwatch.StartNew();
        await Assert.ThrowsAsync<TimeoutException>(
            () => reader.ExtractAsync("/x", 0, TimeSpan.FromMilliseconds(300), CancellationToken.None));

        using var cancelled = new CancellationTokenSource(300);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => reader.ExtractAsync("/x", 0, TimeSpan.FromMinutes(1), cancelled.Token));
        Assert.True(watch.Elapsed < TimeSpan.FromSeconds(15));
    }
}
