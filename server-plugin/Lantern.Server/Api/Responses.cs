namespace Lantern.Server.Api;

public sealed record CapabilitiesResponse(string Version, bool Quotes, bool SyncPlay, long IndexedItems, long IndexedLines);

public sealed record QuotesResponse(IReadOnlyList<QuoteResult> Items);

public sealed record QuoteResult(
    string ItemId,
    string? Name,
    string Type,
    string? SeriesName,
    string? SeriesId,
    int? SeasonNumber,
    int? EpisodeNumber,
    int? Year,
    long StartTicks,
    long EndTicks,
    string Text,
    string Language);
