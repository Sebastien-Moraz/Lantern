using System.Diagnostics;
using System.Globalization;
using MediaBrowser.Controller.MediaEncoding;

namespace Lantern.Server.Subtitles;

public interface ISubtitleReader
{
    /// <summary>Reads a subtitle file next to the video.</summary>
    Task<IReadOnlyList<SubtitleCue>> ReadFileAsync(string path, CancellationToken cancellationToken);

    /// <summary>Extracts an embedded track with ffmpeg.</summary>
    Task<IReadOnlyList<SubtitleCue>> ExtractAsync(string mediaPath, int streamIndex, TimeSpan timeout, CancellationToken cancellationToken);
}

public sealed class SubtitleReader(IMediaEncoder mediaEncoder) : ISubtitleReader
{
    private const long MaxFileSize = 32 * 1024 * 1024;

    public async Task<IReadOnlyList<SubtitleCue>> ReadFileAsync(string path, CancellationToken cancellationToken)
    {
        if (new FileInfo(path).Length > MaxFileSize)
        {
            throw new InvalidDataException("Subtitle file too large");
        }

        var bytes = await File.ReadAllBytesAsync(path, cancellationToken).ConfigureAwait(false);
        return SubtitleParser.Parse(SubtitleParser.Decode(bytes), Path.GetExtension(path));
    }

    public async Task<IReadOnlyList<SubtitleCue>> ExtractAsync(
        string mediaPath,
        int streamIndex,
        TimeSpan timeout,
        CancellationToken cancellationToken)
    {
        using var process = new Process();
        process.StartInfo = new ProcessStartInfo(mediaEncoder.EncoderPath)
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = System.Text.Encoding.UTF8,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        // "file:" so that a colon in the name is not taken for a protocol
        string[] arguments =
        [
            "-nostdin", "-v", "error", "-i", "file:" + mediaPath,
            "-map", "0:" + streamIndex.ToString(CultureInfo.InvariantCulture), "-f", "srt", "-",
        ];
        foreach (var argument in arguments)
        {
            process.StartInfo.ArgumentList.Add(argument);
        }

        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        limit.CancelAfter(timeout);
        process.Start();
        try
        {
            // Both pipes are read together: ffmpeg would block on a full one
            var output = process.StandardOutput.ReadToEndAsync(limit.Token);
            var errors = process.StandardError.ReadToEndAsync(limit.Token);
            await Task.WhenAll(output, errors).ConfigureAwait(false);
            await process.WaitForExitAsync(limit.Token).ConfigureAwait(false);
            if (process.ExitCode != 0)
            {
                var message = (await errors.ConfigureAwait(false)).Trim();
                throw new InvalidDataException($"ffmpeg exited with code {process.ExitCode}: {message[..Math.Min(message.Length, 500)]}");
            }

            return SubtitleParser.Parse(await output.ConfigureAwait(false), ".srt");
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        {
            throw new TimeoutException($"ffmpeg did not finish within {timeout.TotalMinutes:0.#} minutes");
        }
        finally
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
            }
        }
    }
}
