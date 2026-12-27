using Lantern.Server.Configuration;
using MediaBrowser.Common.Configuration;
using MediaBrowser.Common.Plugins;
using MediaBrowser.Model.Plugins;
using MediaBrowser.Model.Serialization;

namespace Lantern.Server;

public sealed class Plugin : BasePlugin<PluginConfiguration>, IHasWebPages
{
    public Plugin(IApplicationPaths applicationPaths, IXmlSerializer xmlSerializer)
        : base(applicationPaths, xmlSerializer)
    {
        Instance = this;
    }

    public static Plugin? Instance { get; private set; }

    /// <summary>The version announced to the clients ("1.0.0").</summary>
    public static string ApiVersion { get; } = typeof(Plugin).Assembly.GetName().Version!.ToString(3);

    public override string Name => "Lantern";

    public override string Description => "Quote search and SyncPlay reactions for Lantern";

    public override Guid Id { get; } = Guid.Parse("a5efbd73-7416-48aa-a1fc-38bd902e5db0");

    public IEnumerable<PluginPageInfo> GetPages() =>
    [
        new PluginPageInfo
        {
            Name = Name,
            EmbeddedResourcePath = "Lantern.Server.Configuration.configPage.html",
        },
    ];
}
