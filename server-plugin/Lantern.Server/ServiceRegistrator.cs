using Lantern.Server.Api;
using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using MediaBrowser.Common.Configuration;
using MediaBrowser.Controller;
using MediaBrowser.Controller.Plugins;
using Microsoft.Extensions.DependencyInjection;

namespace Lantern.Server;

public sealed class ServiceRegistrator : IPluginServiceRegistrator
{
    public void RegisterServices(IServiceCollection serviceCollection, IServerApplicationHost applicationHost)
    {
        serviceCollection.AddSingleton(services => new QuoteIndex(
            Path.Combine(services.GetRequiredService<IApplicationPaths>().DataPath, "lantern", "quotes.db")));
        serviceCollection.AddSingleton<PlaybackMonitor>();
        serviceCollection.AddSingleton(_ => new RequestLimiter(TimeProvider.System));
        serviceCollection.AddSingleton<SubtitleCache>();
        serviceCollection.AddSingleton<ISubtitleReader, SubtitleReader>();
        serviceCollection.AddSingleton<QuoteIndexer>();
        serviceCollection.AddHostedService<NewItemWatcher>();
    }
}
