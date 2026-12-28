using System.Globalization;
using Lantern.Server.Configuration;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.Configuration;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.Library;
using MediaBrowser.Controller.MediaEncoding;
using MediaBrowser.Model.Entities;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Quotes;

public enum IndexOutcome
{
    /// <summary>Already up to date.</summary>
    Unchanged,

    /// <summary>The lines were (re)indexed.</summary>
    Indexed,

    /// <summary>The item has no usable subtitles.</summary>
    NoSubtitles,

    /// <summary>
    /// Unreadable. After a transient failure what was indexed before is kept and the next run tries
    /// again; tracks that are broken for good are only tried again once the item changes.
    /// </summary>
    Failed,
}

/// <summary>Reads the subtitles of an item and puts them in the index.</summary>
public sealed class QuoteIndexer(
    QuoteIndex index,
    ISubtitleReader reader,
    SubtitleCache cache,
    PlaybackMonitor playback,
    IMediaSourceManager mediaSourceManager,
    IServerConfigurationManager serverConfiguration,
    ILogger<QuoteIndexer> logger)
{
    /// <summary>How many tracks are tried when the best ones are unreadable or empty.</summary>
    private const int MaxAttempts = 3;

    // One file at a time: the scheduled task and the new items must not compete for the disks
    private readonly SemaphoreSlim _turn = new(1, 1);

    public async Task<IndexOutcome> IndexAsync(BaseItem item, CancellationToken cancellationToken)
    {
        await _turn.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            return await IndexCoreAsync(item, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _turn.Release();
        }
    }

    private async Task<IndexOutcome> IndexCoreAsync(BaseItem item, CancellationToken cancellationToken)
    {
        var settings = Plugin.Instance?.Configuration ?? new PluginConfiguration();
        var languages = SubtitleSelector.PreferredLanguages(
            settings.PreferredLanguages,
            serverConfiguration.Configuration.PreferredMetadataLanguage);
        var streams = mediaSourceManager.GetMediaStreams(item.Id);
        var tracks = SubtitleSelector.Rank(streams, languages);

        var date = item.DateModified.Ticks;
        var signature = Signature(languages, tracks);
        if (index.GetState(item.Id) is { } known && known.DateModifiedTicks == date && known.Signature == signature)
        {
            return IndexOutcome.Unchanged;
        }

        if (settings.PauseDuringPlayback)
        {
            await playback.WaitUntilIdleAsync(cancellationToken).ConfigureAwait(false);
        }

        var limits = new ExtractionLimits(
            TimeSpan.FromMinutes(Math.Clamp(settings.ExtractionTimeoutMinutes, 1, 120)),
            Math.Max(settings.MaxReadRateMegabytes, 0) * 1_000_000L,
            settings.PauseDuringPlayback);
        MediaStream[] candidates = [.. tracks.Take(MaxAttempts)];
        var embedded = new EmbeddedTracks(reader, cache, item, streams, [.. candidates.Where(track => !track.IsExternal)], limits);
        var failed = false;
        var retry = false;
        foreach (var track in candidates)
        {
            cancellationToken.ThrowIfCancellationRequested();
            IReadOnlyList<SubtitleCue> cues;
            try
            {
                cues = await ReadAsync(item, track, embedded, cancellationToken).ConfigureAwait(false);
            }
            catch (Exception e) when (e is not OperationCanceledException)
            {
                logger.LogWarning("Subtitle track {Index} of {Path} could not be read: {Message}", track.Index, item.Path, e.Message);
                failed = true;
                // Only bad content fails the same way every time; anything else may pass
                retry |= e is not InvalidDataException;
                continue;
            }

            if (cues.Count > 0)
            {
                // A better track may work next time: the different signature makes the next run try it again
                var state = new IndexedState(date, retry ? signature + "|retry" : signature, SubtitleSelector.NormalizeLanguage(track.Language));
                index.Replace(item.Id, state, cues);
                return IndexOutcome.Indexed;
            }
        }

        if (retry)
        {
            return IndexOutcome.Failed;
        }

        // Also remembered when the tracks are broken: they are not extracted again every night
        index.Replace(item.Id, new IndexedState(date, signature, string.Empty), []);
        return failed ? IndexOutcome.Failed : IndexOutcome.NoSubtitles;
    }

    private Task<IReadOnlyList<SubtitleCue>> ReadAsync(
        BaseItem item,
        MediaStream track,
        EmbeddedTracks embedded,
        CancellationToken cancellationToken)
    {
        var path = track.IsExternal ? track.Path : item.Path;
        if (!File.Exists(path))
        {
            // Disk not mounted, folder of a disc, remote stream…
            throw new FileNotFoundException("file not found: " + path);
        }

        return track.IsExternal
            ? reader.ReadFileAsync(path, cancellationToken)
            : embedded.ReadAsync(track, cancellationToken);
    }

    /// <summary>
    /// What the choice of the track depends on, besides the date of the video: a subtitle file added
    /// or edited, or another preferred language, must index the item again.
    /// </summary>
    private static string Signature(IReadOnlyList<string> languages, IReadOnlyList<MediaStream> tracks) =>
        string.Join('|', tracks
            .Select(track => string.Create(
                CultureInfo.InvariantCulture,
                $"{track.Index}:{track.Language}:{track.Codec}:{(track.IsExternal ? track.Path + ":" + File.GetLastWriteTimeUtc(track.Path).Ticks : null)}"))
            .Prepend(string.Join(',', languages)));

    /// <summary>
    /// The embedded tracks to try for one item. The first that is not in Jellyfin's cache makes
    /// ffmpeg extract them all, so that the video is not read again for the next ones.
    /// </summary>
    private sealed class EmbeddedTracks(
        ISubtitleReader reader,
        SubtitleCache cache,
        BaseItem item,
        IReadOnlyList<MediaStream> streams,
        MediaStream[] candidates,
        ExtractionLimits limits)
    {
        private Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>>? _extraction;

        public async Task<IReadOnlyList<SubtitleCue>> ReadAsync(MediaStream track, CancellationToken cancellationToken)
        {
            var cached = await cache.ReadAsync(item, track, cancellationToken).ConfigureAwait(false);
            if (cached.Count > 0)
            {
                return cached;
            }

            // Kept even when it fails: a video that is too slow is not read again
            _extraction ??= ExtractAsync(candidates, cancellationToken);
            try
            {
                var tracks = await _extraction.ConfigureAwait(false);
                return tracks[Array.IndexOf(candidates, track)];
            }
            catch (InvalidDataException) when (candidates.Length > 1)
            {
                // One bad track (no decoder, text that is not UTF-8…) makes the whole run fail, and what
                // it wrote for the others may be cut short: read them one by one, up to the first good one
                return (await ExtractAsync([track], cancellationToken).ConfigureAwait(false))[0];
            }
        }

        // Jellyfin numbers the external tracks too: FindIndex gives the number inside the file
        private Task<IReadOnlyList<IReadOnlyList<SubtitleCue>>> ExtractAsync(IReadOnlyList<MediaStream> tracks, CancellationToken cancellationToken) =>
            reader.ExtractAsync(item.Path, [.. tracks.Select(track => EncodingHelper.FindIndex(streams, track))], limits, cancellationToken);
    }
}
