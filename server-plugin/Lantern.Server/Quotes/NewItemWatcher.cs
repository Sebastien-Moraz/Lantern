using System.Threading.Channels;
using MediaBrowser.Controller.Entities.Movies;
using MediaBrowser.Controller.Entities.TV;
using MediaBrowser.Controller.Library;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Quotes;

/// <summary>Indexes the films and episodes added to the library, without waiting for the daily task.</summary>
public sealed class NewItemWatcher(
    ILibraryManager libraryManager,
    QuoteIndexer indexer,
    ILogger<NewItemWatcher> logger) : BackgroundService
{
    /// <summary>An item is announced before its tracks are known: leave the server time to probe the file.</summary>
    private static readonly TimeSpan _delay = TimeSpan.FromMinutes(2);

    private readonly Channel<(Guid Id, DateTime Due)> _queue = Channel.CreateUnbounded<(Guid, DateTime)>();

    public override Task StartAsync(CancellationToken cancellationToken)
    {
        libraryManager.ItemAdded += OnItemAdded;
        return base.StartAsync(cancellationToken);
    }

    public override Task StopAsync(CancellationToken cancellationToken)
    {
        libraryManager.ItemAdded -= OnItemAdded;
        return base.StopAsync(cancellationToken);
    }

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await foreach (var (id, due) in _queue.Reader.ReadAllAsync(stoppingToken).ConfigureAwait(false))
        {
            var wait = due - DateTime.UtcNow;
            if (wait > TimeSpan.Zero)
            {
                await Task.Delay(wait, stoppingToken).ConfigureAwait(false);
            }

            try
            {
                if (libraryManager.GetItemById(id) is { } item)
                {
                    await indexer.IndexAsync(item, stoppingToken).ConfigureAwait(false);
                }
            }
            catch (Exception e) when (e is not OperationCanceledException)
            {
                logger.LogError(e, "Could not index the subtitles of the new item {Id}", id);
            }
        }
    }

    private void OnItemAdded(object? sender, ItemChangeEventArgs e)
    {
        if (e.Item is Movie or Episode && !e.Item.IsVirtualItem)
        {
            _queue.Writer.TryWrite((e.Item.Id, DateTime.UtcNow + _delay));
        }
    }
}
