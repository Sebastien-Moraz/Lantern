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
    /// How long ffmpeg may take to extract one embedded track: it has to read the whole file.
    /// </summary>
    public int ExtractionTimeoutMinutes { get; set; } = 10;
}
