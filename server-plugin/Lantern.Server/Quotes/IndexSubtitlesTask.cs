using Jellyfin.Data.Enums;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.Library;
using MediaBrowser.Model.Tasks;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Quotes;

/// <summary>Brings the index up to date with the whole library.</summary>
public sealed class IndexSubtitlesTask(
    ILibraryManager libraryManager,
    QuoteIndex index,
    QuoteIndexer indexer,
    ILogger<IndexSubtitlesTask> logger) : IScheduledTask
{
    public string Name => "Lantern: Index subtitles (Quotes)";

    public string Key => "LanternIndexSubtitles";

    public string Description => "Reads the subtitles of the films and episodes, so that Lantern can find them from a line of dialogue.";

    public string Category => "Lantern";

    public IEnumerable<TaskTriggerInfo> GetDefaultTriggers() =>
    [
        new TaskTriggerInfo { Type = TaskTriggerInfoType.DailyTrigger, TimeOfDayTicks = TimeSpan.FromHours(3).Ticks },
    ];

    public async Task ExecuteAsync(IProgress<double> progress, CancellationToken cancellationToken)
    {
        var ids = libraryManager.GetItemIds(new InternalItemsQuery
        {
            IncludeItemTypes = [BaseItemKind.Movie, BaseItemKind.Episode],
            IsVirtualItem = false,
            Recursive = true,
        });

        var outcomes = new Dictionary<IndexOutcome, int>();
        for (var i = 0; i < ids.Count; i++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (libraryManager.GetItemById(ids[i]) is { } item)
            {
                IndexOutcome outcome;
                try
                {
                    outcome = await indexer.IndexAsync(item, cancellationToken).ConfigureAwait(false);
                }
                catch (Exception e) when (e is not OperationCanceledException)
                {
                    // One bad item must not stop the others
                    logger.LogError(e, "Could not index the subtitles of {Path}", item.Path);
                    outcome = IndexOutcome.Failed;
                }

                outcomes[outcome] = outcomes.GetValueOrDefault(outcome) + 1;
            }

            progress.Report(100d * (i + 1) / ids.Count);
        }

        var removed = index.RemoveMissing(ids.ToHashSet());
        logger.LogInformation(
            "Subtitles: {Indexed} indexed, {Unchanged} unchanged, {None} without text subtitles, {Failed} failed, {Removed} removed",
            outcomes.GetValueOrDefault(IndexOutcome.Indexed),
            outcomes.GetValueOrDefault(IndexOutcome.Unchanged),
            outcomes.GetValueOrDefault(IndexOutcome.NoSubtitles),
            outcomes.GetValueOrDefault(IndexOutcome.Failed),
            removed);
    }
}
