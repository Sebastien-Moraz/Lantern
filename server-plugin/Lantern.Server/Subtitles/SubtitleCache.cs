using System.Globalization;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.IO;
using MediaBrowser.Model.Entities;

namespace Lantern.Server.Subtitles;

/// <summary>
/// The embedded tracks that Jellyfin already extracted for its players. Only looked up here:
/// asking <c>ISubtitleEncoder</c> for a missing one would make it read the whole video at full speed.
/// </summary>
public sealed class SubtitleCache(IPathManager pathManager)
{
    /// <summary>The lines of the track, or nothing when it is not in the cache or out of date.</summary>
    public async Task<IReadOnlyList<SubtitleCue>> ReadAsync(BaseItem item, MediaStream track, CancellationToken cancellationToken)
    {
        // Same names as Jellyfin's SubtitleEncoder: ASS is copied, the other text formats become SubRip
        var extension = track.Codec?.ToLowerInvariant() is "ass" or "ssa" ? "." + track.Codec : ".srt";
        var path = pathManager.GetSubtitlePath(item.Id.ToString("N", CultureInfo.InvariantCulture), track.Index, extension);
        if (path is null)
        {
            return [];
        }

        try
        {
            // Written once the extraction is over, with the size and date of the video: without it the
            // file may be incomplete, or come from a video that was replaced since
            var meta = await File.ReadAllTextAsync(path + ".meta", cancellationToken).ConfigureAwait(false);
            var video = new FileInfo(item.Path);
            if (meta != string.Create(CultureInfo.InvariantCulture, $"{video.Length}:{video.LastWriteTimeUtc.Ticks}"))
            {
                return [];
            }

            SubtitleReader.CheckSize(path);
            var bytes = await File.ReadAllBytesAsync(path, cancellationToken).ConfigureAwait(false);
            return SubtitleParser.Parse(SubtitleParser.Decode(bytes), extension, cancellationToken);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return [];
        }
    }
}
