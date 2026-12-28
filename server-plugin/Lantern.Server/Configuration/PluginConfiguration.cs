using MediaBrowser.Model.Plugins;

namespace Lantern.Server.Configuration;

public sealed class PluginConfiguration : BasePluginConfiguration
{
    /// <summary>
    /// Subtitle languages in order of preference, separated by commas. The server's metadata
    /// language comes next, then any other text track.
    /// </summary>
    public string PreferredLanguages { get; set; } = "fre,eng";

    /// <summary>
    /// How long ffmpeg may take to extract the embedded tracks of a file: it has to read all of it.
    /// The time it is suspended, by the two settings below, does not count.
    /// </summary>
    public int ExtractionTimeoutMinutes { get; set; } = 10;

    /// <summary>
    /// Average rate at which ffmpeg may read the videos, in megabytes per second. 0: no limit.
    /// Only enforced on Linux.
    /// </summary>
    public int MaxReadRateMegabytes { get; set; } = 30;

    /// <summary>
    /// Whether indexing waits while someone is playing something on the server. On Linux this also
    /// suspends the extraction in progress; elsewhere it only applies between two items.
    /// </summary>
    public bool PauseDuringPlayback { get; set; } = true;
}
