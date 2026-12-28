using MediaBrowser.Controller.Session;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Subtitles;

/// <summary>Knows whether someone is watching or listening to something on the server.</summary>
public sealed class PlaybackMonitor(ISessionManager sessionManager, ILogger<PlaybackMonitor> logger)
{
    internal TimeSpan PollInterval { get; init; } = TimeSpan.FromSeconds(5);

    /// <summary>A paused player does not count. The server itself forgets the players that vanished.</summary>
    public bool IsPlaying => sessionManager.Sessions.Any(
        session => session.NowPlayingItem is not null && session.PlayState?.IsPaused != true);

    public async Task WaitUntilIdleAsync(CancellationToken cancellationToken)
    {
        if (!IsPlaying)
        {
            return;
        }

        logger.LogInformation("Subtitle indexing paused during playback");
        do
        {
            await Task.Delay(PollInterval, cancellationToken).ConfigureAwait(false);
        }
        while (IsPlaying);
        logger.LogInformation("Subtitle indexing resumed");
    }
}
