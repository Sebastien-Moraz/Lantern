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

    /// <summary>Unreadable for now: what was indexed before is kept, and the next run tries again.</summary>
    Failed,
}

/// <summary>Reads the subtitles of an item and puts them in the index.</summary>
public sealed class QuoteIndexer(
    QuoteIndex index,
    ISubtitleReader reader,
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

        var timeout = TimeSpan.FromMinutes(Math.Clamp(settings.ExtractionTimeoutMinutes, 1, 120));
        var failed = false;
        foreach (var track in tracks.Take(MaxAttempts))
        {
            cancellationToken.ThrowIfCancellationRequested();
            IReadOnlyList<SubtitleCue> cues;
            try
            {
                cues = await ReadAsync(item, streams, track, timeout, cancellationToken).ConfigureAwait(false);
            }
            catch (Exception e) when (e is not OperationCanceledException)
            {
                logger.LogWarning("Subtitle track {Index} of {Path} could not be read: {Message}", track.Index, item.Path, e.Message);
                failed = true;
                continue;
            }

            if (cues.Count > 0)
            {
                // Not the best track: the different signature makes the next run try that one again
                var state = new IndexedState(date, failed ? signature + "|retry" : signature, SubtitleSelector.NormalizeLanguage(track.Language));
                index.Replace(item.Id, state, cues);
                return IndexOutcome.Indexed;
            }
        }

        if (failed)
        {
            return IndexOutcome.Failed;
        }

        index.Replace(item.Id, new IndexedState(date, signature, string.Empty), []);
        return IndexOutcome.NoSubtitles;
    }

    private Task<IReadOnlyList<SubtitleCue>> ReadAsync(
        BaseItem item,
        IReadOnlyList<MediaStream> streams,
        MediaStream track,
        TimeSpan timeout,
        CancellationToken cancellationToken)
    {
        var path = track.IsExternal ? track.Path : item.Path;
        if (!File.Exists(path))
        {
            // Disk not mounted, folder of a disc, remote stream…
            throw new FileNotFoundException("file not found: " + path);
        }

        // Jellyfin numbers the external tracks too: FindIndex gives the number inside the file
        return track.IsExternal
            ? reader.ReadFileAsync(path, cancellationToken)
            : reader.ExtractAsync(path, EncodingHelper.FindIndex(streams, track), timeout, cancellationToken);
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
}
