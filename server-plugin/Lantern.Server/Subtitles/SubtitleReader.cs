using System.Globalization;
using MediaBrowser.Controller.MediaEncoding;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Subtitles;

public interface ISubtitleReader
{
    /// <summary>Reads a subtitle file next to the video.</summary>
    /// <exception cref="InvalidDataException">The content is unusable: reading it again would fail too.</exception>
    Task<IReadOnlyList<SubtitleCue>> ReadFileAsync(string path, CancellationToken cancellationToken);

    /// <summary>
    /// Extracts embedded tracks with ffmpeg, which reads the whole file: once, however many tracks.
    /// The result has one list of lines per requested track, in the same order.
    /// </summary>
    /// <exception cref="InvalidDataException">
    /// ffmpeg cannot read this content: it would fail again. One bad track is enough, and the lines
    /// of the others may then be incomplete.
    /// </exception>
    /// <exception cref="IOException">ffmpeg failed because of the machine: it may succeed later.</exception>
    Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>> ExtractAsync(
        string mediaPath,
        IReadOnlyList<int> streamIndexes,
        ExtractionLimits limits,
        CancellationToken cancellationToken);
}

public sealed class SubtitleReader(IMediaEncoder mediaEncoder, PlaybackMonitor playback, ILogger<SubtitleReader> logger) : ISubtitleReader
{
    internal const long MaxFileSize = 32 * 1024 * 1024;

    // What ffmpeg prints (never translated) when the disks, the network or the memory let it down
    private static readonly string[] _machineErrors =
    [
        "No space left on device", "Disk quota exceeded", "Read-only file system", "Input/output error", "I/O error",
        "No such file or directory", "No such device", "Permission denied", "Stale file handle",
        "Transport endpoint is not connected", "Host is down", "No route to host", "Network is unreachable",
        "Connection reset", "Connection timed out", "Resource temporarily unavailable", "Cannot allocate memory",
        "Too many open files",
    ];

    public async Task<IReadOnlyList<SubtitleCue>> ReadFileAsync(string path, CancellationToken cancellationToken)
    {
        CheckSize(path);
        var bytes = await File.ReadAllBytesAsync(path, cancellationToken).ConfigureAwait(false);
        return SubtitleParser.Parse(SubtitleParser.Decode(bytes), Path.GetExtension(path), cancellationToken);
    }

    /// <summary>To call before reading a subtitle file into memory.</summary>
    internal static void CheckSize(string path)
    {
        if (new FileInfo(path).Length > MaxFileSize)
        {
            throw new InvalidDataException("Subtitle file too large");
        }
    }

    public async Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>> ExtractAsync(
        string mediaPath,
        IReadOnlyList<int> streamIndexes,
        ExtractionLimits limits,
        CancellationToken cancellationToken)
    {
        // Files and not pipes: ffmpeg writes several outputs at once
        var folder = Directory.CreateTempSubdirectory("lantern-subtitles-");
        try
        {
            string[] outputs = [.. streamIndexes.Select((_, i) => Path.Combine(folder.FullName, i.ToString(CultureInfo.InvariantCulture) + ".srt"))];
            var (exitCode, errors) = await BackgroundProcess.RunAsync(
                mediaEncoder.EncoderPath, Arguments(mediaPath, streamIndexes, outputs), limits, playback, logger, cancellationToken).ConfigureAwait(false);
            if (exitCode != 0)
            {
                var message = errors.Trim();
                var failure = $"ffmpeg exited with code {exitCode}: {message[^Math.Min(message.Length, 500)..]}";
                throw IsMachineFailure(exitCode, message) ? new IOException(failure) : new InvalidDataException(failure);
            }

            var tracks = new List<IReadOnlyList<SubtitleCue>>();
            foreach (var output in outputs)
            {
                CheckSize(output);
                var text = await File.ReadAllTextAsync(output, cancellationToken).ConfigureAwait(false);
                tracks.Add(SubtitleParser.Parse(text, ".srt", cancellationToken));
            }

            return tracks;
        }
        finally
        {
            DeleteFolder(folder);
        }
    }

    /// <summary>Whether ffmpeg failed for a reason that has nothing to do with the content of the file.</summary>
    internal static bool IsMachineFailure(int exitCode, string errors) =>
        // 126 and 127: the shell could not run it. 130, 137, 143: interrupted or killed (out of memory…).
        // 255: ffmpeg's own answer to a signal
        exitCode is 126 or 127 or 130 or 137 or 143 or 255
        || _machineErrors.Any(error => errors.Contains(error, StringComparison.OrdinalIgnoreCase));

    internal static IReadOnlyList<string> Arguments(string mediaPath, IReadOnlyList<int> streamIndexes, IReadOnlyList<string> outputs) =>
    [
        // "file:" so that a colon in the name is not taken for a protocol. The whitelist keeps a crafted
        // file (playlist…) from making ffmpeg open anything on the network
        "-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file,crypto,data", "-i", "file:" + mediaPath,
        .. streamIndexes.Zip(outputs).SelectMany(track => (string[])
        [
            // One byte more than accepted: an output that ffmpeg cut short is then refused, not read
            "-map", "0:" + track.First.ToString(CultureInfo.InvariantCulture),
            "-fs", (MaxFileSize + 1).ToString(CultureInfo.InvariantCulture), "-f", "srt", "file:" + track.Second,
        ]),
    ];

    private void DeleteFolder(DirectoryInfo folder)
    {
        try
        {
            folder.Delete(recursive: true);
        }
        catch (IOException e)
        {
            // Possible on Windows just after ffmpeg was killed
            logger.LogWarning("Could not delete {Path}: {Message}", folder.FullName, e.Message);
        }
    }
}
