using System.Diagnostics;
using Lantern.Server.Subtitles;
using Microsoft.Extensions.Logging.Abstractions;

namespace Lantern.Server.Tests;

public sealed class BackgroundProcessTests : IDisposable
{
    private static readonly ExtractionLimits _limits = new(TimeSpan.FromSeconds(30), 0, PauseDuringPlayback: true);

    private readonly TempFolder _folder = new();
    private readonly FakePlayback _playback = new();

    public void Dispose() => _folder.Dispose();

    private Task<(int ExitCode, string Errors)> Run(string script, ExtractionLimits limits, CancellationToken cancellationToken = default) =>
        BackgroundProcess.RunAsync(
            _folder.Script(script), ["a b", "$c"], limits, _playback.Monitor, NullLogger.Instance, cancellationToken);

    private static async Task Until(Func<bool> condition)
    {
        var watch = Stopwatch.StartNew();
        while (!condition())
        {
            Assert.True(watch.Elapsed < TimeSpan.FromSeconds(10));
            await Task.Delay(20);
        }
    }

    [Fact]
    public async Task RunsAtTheLowestPriority()
    {
        var (exitCode, errors) = await Run("nice >&2; ionice -p $$ >&2; echo \"$1|$2\" >&2; exit 3", _limits);
        Assert.Equal(3, exitCode);
        Assert.Equal(["19", "idle", "a b|$c"], errors.Split('\n', StringSplitOptions.RemoveEmptyEntries));
    }

    [Fact]
    public async Task KeepsOnlyTheEndOfTheErrors()
    {
        var (exitCode, errors) = await Run("i=0; while [ $i -lt 2000 ]; do echo 0123456789 >&2; i=$((i + 1)); done; echo last >&2", _limits);
        Assert.Equal(0, exitCode);
        Assert.Equal(BackgroundProcess.MaxErrorLength, errors.Length);
        Assert.EndsWith("0123456789\nlast\n", errors, StringComparison.Ordinal);
    }

    [Fact]
    public async Task RunsWithoutIoniceAndNice()
    {
        var start = BackgroundProcess.StartInfo(_folder.Script("echo \"$1\" >&2"), ["a b"], useShell: true);
        start.Environment["PATH"] = "/nonexistent";
        using var process = Process.Start(start)!;
        Assert.Equal("a b\n", await process.StandardError.ReadToEndAsync());
        await process.WaitForExitAsync();
        Assert.Equal(0, process.ExitCode);
    }

    [Fact]
    public void RunsTheCommandDirectlyWithoutAShell()
    {
        var start = BackgroundProcess.StartInfo("ffmpeg.exe", ["-i", "a b"], useShell: false);
        Assert.Equal("ffmpeg.exe", start.FileName);
        Assert.Equal(["-i", "a b"], start.ArgumentList);
    }

    [Fact]
    public void LimiterKeepsTheAverageRate()
    {
        static TimeSpan Ms(int value) => TimeSpan.FromMilliseconds(value);
        var limiter = new RateLimiter(1000);
        Assert.Equal(TimeSpan.Zero, limiter.Rest(50, Ms(100)));
        Assert.Equal(Ms(400), limiter.Rest(550, Ms(200))); // 500 bytes since t=100: due at t=600
        Assert.Equal(Ms(50), limiter.Rest(700, Ms(700))); // 150 bytes since t=600
        Assert.Equal(TimeSpan.Zero, limiter.Rest(700, Ms(5000)));
        Assert.Equal(Ms(900), limiter.Rest(1700, Ms(5100))); // the idle seconds are not saved up
        Assert.Equal(TimeSpan.Zero, new RateLimiter(0).Rest(long.MaxValue, Ms(1)));
    }

    [Fact]
    public async Task LimitsTheReadRate()
    {
        // A fast CPU reads 4 GB before the second poll, so the shell stays alive after dd: /proc then counts
        // what dd read as its own. Without a limit this takes about a second, with it about four.
        var watch = Stopwatch.StartNew();
        var (exitCode, errors) = await Run(
            "dd if=/dev/zero of=/dev/null bs=1M count=4000 status=none; sleep 1",
            _limits with { BytesPerSecond = 1_000_000_000 });
        Assert.Equal((0, string.Empty), (exitCode, errors));
        Assert.True(watch.Elapsed > TimeSpan.FromSeconds(3), $"finished in {watch.Elapsed}");
    }

    [Fact]
    public async Task IsSuspendedDuringPlayback()
    {
        var started = Path.Combine(_folder.Path, "started");
        var script = $"echo $$ > '{started}.tmp'; mv '{started}.tmp' '{started}'; exec sleep 2";
        var run = Run(script, _limits with { Timeout = TimeSpan.FromSeconds(6) });
        await Until(() => File.Exists(started));
        var id = File.ReadAllText(started).Trim();
        bool Suspended() => File.ReadAllText($"/proc/{id}/stat").Split(") ")[1][0] == 'T';

        _playback.Play();
        await Until(Suspended);
        await Task.Delay(2500);
        Assert.False(run.IsCompleted);

        _playback.Stop();
        Assert.Equal(0, (await run.WaitAsync(TimeSpan.FromSeconds(10))).ExitCode);
    }

    [Fact]
    public async Task CancellationEndsASuspendedProcess()
    {
        var started = Path.Combine(_folder.Path, "started");
        using var cancelled = new CancellationTokenSource();
        var run = Run($"echo $$ > '{started}.tmp'; mv '{started}.tmp' '{started}'; exec sleep 60", _limits, cancelled.Token);
        await Until(() => File.Exists(started));
        var id = File.ReadAllText(started).Trim();
        _playback.Play();
        await Until(() => File.ReadAllText($"/proc/{id}/stat").Split(") ")[1][0] == 'T');

        await cancelled.CancelAsync();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => run);
        Assert.False(Directory.Exists("/proc/" + id)); // already gone, not just killed
    }

    [Fact]
    public void OnlyActivePlayersCount()
    {
        Assert.False(_playback.Monitor.IsPlaying);
        _playback.Play();
        Assert.True(_playback.Monitor.IsPlaying);
        _playback.Play(paused: true);
        Assert.False(_playback.Monitor.IsPlaying);
    }
}
