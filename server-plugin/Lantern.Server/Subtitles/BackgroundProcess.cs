using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Subtitles;

/// <summary>What an extraction may take from the server.</summary>
/// <param name="Timeout">How long ffmpeg may run, not counting the time it is suspended.</param>
/// <param name="BytesPerSecond">Average read rate, 0 for no limit.</param>
/// <param name="PauseDuringPlayback">Whether to suspend ffmpeg while someone is playing something.</param>
public sealed record ExtractionLimits(TimeSpan Timeout, long BytesPerSecond, bool PauseDuringPlayback);

/// <summary>
/// Runs a command at the lowest priority. On Linux it is also suspended (SIGSTOP) whenever it read
/// more than its share, and during playback. ffmpeg's own <c>-readrate</c> cannot do this: it only
/// slows down when it meets a packet of the chosen tracks, so it reads at full speed through an
/// empty or forced track.
/// </summary>
internal static class BackgroundProcess
{
    /// <summary>How much of the end of the error output is kept: a broken file can make ffmpeg print without end.</summary>
    internal const int MaxErrorLength = 8 * 1024;

    private const int SigCont = 18;
    private const int SigStop = 19;

    // Every step is optional: ionice or nice may be missing or forbidden in a container.
    // The adjustment is relative and capped: 39 gives 19 even when the server itself has a high priority.
    // "exec" keeps the process id, so that signals and /proc concern ffmpeg itself.
    private const string LowPriorityScript =
        "ionice -c 3 -p $$ >/dev/null 2>&1; command -v nice >/dev/null 2>&1 && exec nice -n 39 \"$0\" \"$@\"; exec \"$0\" \"$@\"";

    private static readonly TimeSpan _tick = TimeSpan.FromMilliseconds(50);
    private static readonly TimeSpan _killWait = TimeSpan.FromSeconds(2);
    private static readonly TimeSpan _playbackCheck = TimeSpan.FromSeconds(1);

    public static ProcessStartInfo StartInfo(string command, IEnumerable<string> arguments, bool useShell)
    {
        IEnumerable<string> line = useShell ? ["/bin/sh", "-c", LowPriorityScript, command, .. arguments] : [command, .. arguments];
        return new ProcessStartInfo(line.First(), line.Skip(1))
        {
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
    }

    /// <summary>Returns the exit code and the end of the error output.</summary>
    public static async Task<(int ExitCode, string Errors)> RunAsync(
        string command,
        IEnumerable<string> arguments,
        ExtractionLimits limits,
        PlaybackMonitor playback,
        ILogger logger,
        CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var useShell = OperatingSystem.IsLinux() && File.Exists("/bin/sh");
        using var process = new Process { StartInfo = StartInfo(command, arguments, useShell) };
        process.Start();
        try
        {
            if (!useShell)
            {
                LowerPriority(process);
            }

            var errors = ReadTailAsync(process.StandardError, cancellationToken);
            await SuperviseAsync(process, limits, playback, logger, cancellationToken).ConfigureAwait(false);
            return (process.ExitCode, await errors.ConfigureAwait(false));
        }
        finally
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true); // also ends a suspended process

                // It must be gone before the caller deletes its files. Bounded: a stuck disk can delay it
                await Task.WhenAny(process.WaitForExitAsync(CancellationToken.None), Task.Delay(_killWait, CancellationToken.None)).ConfigureAwait(false);
            }
        }
    }

    private static async Task<string> ReadTailAsync(StreamReader reader, CancellationToken cancellationToken)
    {
        var tail = new StringBuilder();
        var buffer = new char[4096];
        int read;
        while ((read = await reader.ReadAsync(buffer, cancellationToken).ConfigureAwait(false)) > 0)
        {
            tail.Append(buffer, 0, read);
            if (tail.Length > MaxErrorLength)
            {
                tail.Remove(0, tail.Length - MaxErrorLength);
            }
        }

        return tail.ToString();
    }

    /// <summary>What the process read so far, page cache included. Null when unknown.</summary>
    internal static long? BytesRead(int processId)
    {
        try
        {
            var line = File.ReadLines($"/proc/{processId}/io").First(line => line.StartsWith("rchar:", StringComparison.Ordinal));
            return long.Parse(line.AsSpan(6), NumberStyles.AllowLeadingWhite, CultureInfo.InvariantCulture);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            return null;
        }
    }

    private static async Task SuperviseAsync(
        Process process,
        ExtractionLimits limits,
        PlaybackMonitor playback,
        ILogger logger,
        CancellationToken cancellationToken)
    {
        var exit = process.WaitForExitAsync(cancellationToken);
        var limiter = new RateLimiter(limits.BytesPerSecond);
        var clock = Stopwatch.StartNew();
        var running = Stopwatch.StartNew();
        var nextPlaybackCheck = TimeSpan.Zero;
        var canLimit = OperatingSystem.IsLinux() && limits.BytesPerSecond > 0;

        while (!exit.IsCompleted)
        {
            if (running.Elapsed > limits.Timeout)
            {
                throw new TimeoutException($"ffmpeg did not finish within {limits.Timeout.TotalMinutes:0.#} minutes");
            }

            if (limits.PauseDuringPlayback && clock.Elapsed >= nextPlaybackCheck)
            {
                if (playback.IsPlaying)
                {
                    await SuspendAsync(process, running, () => playback.WaitUntilIdleAsync(cancellationToken)).ConfigureAwait(false);
                }

                nextPlaybackCheck = clock.Elapsed + _playbackCheck;
            }

            if (canLimit)
            {
                if (BytesRead(process.Id) is { } bytes)
                {
                    var rest = limiter.Rest(bytes, clock.Elapsed);
                    if (rest > TimeSpan.Zero)
                    {
                        await SuspendAsync(process, running, () => Task.Delay(rest, cancellationToken)).ConfigureAwait(false);
                    }
                }
                else if (!process.HasExited)
                {
                    logger.LogWarning("The read rate of ffmpeg is unknown: it is not limited");
                    canLimit = false;
                }
            }

            await Task.WhenAny(exit, Task.Delay(_tick, cancellationToken)).ConfigureAwait(false);
            cancellationToken.ThrowIfCancellationRequested();
        }

        await exit.ConfigureAwait(false);
    }

    private static async Task SuspendAsync(Process process, Stopwatch running, Func<Task> wait)
    {
        if (!OperatingSystem.IsLinux() || process.HasExited || Kill(process.Id, SigStop) != 0)
        {
            return;
        }

        running.Stop();
        await wait().ConfigureAwait(false); // when cancelled, the process is killed by the caller
        running.Start();
        if (!process.HasExited)
        {
            _ = Kill(process.Id, SigCont);
        }
    }

    private static void LowerPriority(Process process)
    {
        try
        {
            process.PriorityClass = ProcessPriorityClass.Idle;
        }
        catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception or PlatformNotSupportedException)
        {
            // Already finished, or not allowed
        }
    }

    [DllImport("libc", EntryPoint = "kill")]
    private static extern int Kill(int processId, int signal);
}
