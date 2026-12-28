using System.Globalization;
using MediaBrowser.Controller.MediaEncoding;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Subtitles;

public interface ISubtitleReader
{
    /// <summary>Reads a subtitle file next to the video.</summary>
    Task<IReadOnlyList<SubtitleCue>> ReadFileAsync(string path, CancellationToken cancellationToken);

    /// <summary>
    /// Extracts embedded tracks with ffmpeg, which reads the whole file: once, however many tracks.
    /// The result has one list of lines per requested track, in the same order.
    /// </summary>
    /// <exception cref="TracksRefusedException">ffmpeg cannot read one of the tracks.</exception>
    Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>> ExtractAsync(
        string mediaPath,
        IReadOnlyList<int> streamIndexes,
        ExtractionLimits limits,
        CancellationToken cancellationToken);
}

/// <summary>ffmpeg gave up without a single line. One bad track is enough: the others may be fine.</summary>
public sealed class TracksRefusedException(string message) : Exception(message);

public sealed class SubtitleReader(IMediaEncoder mediaEncoder, PlaybackMonitor playback, ILogger<SubtitleReader> logger) : ISubtitleReader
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
                message = $"ffmpeg exited with code {exitCode}: {message[..Math.Min(message.Length, 500)]}";
                throw outputs.Any(output => new FileInfo(output) is { Exists: true, Length: > 0 })
                    ? new InvalidDataException(message)
                    : new TracksRefusedException(message);
            }

            var tracks = new List<IReadOnlyList<SubtitleCue>>();
            foreach (var output in outputs)
            {
                tracks.Add(SubtitleParser.Parse(await File.ReadAllTextAsync(output, cancellationToken).ConfigureAwait(false), ".srt"));
            }

            return tracks;
        }
        finally
        {
            DeleteFolder(folder);
        }
    }

    internal static IReadOnlyList<string> Arguments(string mediaPath, IReadOnlyList<int> streamIndexes, IReadOnlyList<string> outputs) =>
    [
        // "file:" so that a colon in the name is not taken for a protocol
        "-nostdin", "-y", "-v", "error", "-i", "file:" + mediaPath,
        .. streamIndexes.Zip(outputs).SelectMany(track => (string[])
        [
            "-map", "0:" + track.First.ToString(CultureInfo.InvariantCulture), "-f", "srt", "file:" + track.Second,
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
