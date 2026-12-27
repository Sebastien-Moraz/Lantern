using MediaBrowser.Model.Entities;

namespace Lantern.Server.Subtitles;

/// <summary>Chooses which subtitle track of an item is indexed.</summary>
public static class SubtitleSelector
{
    // Codes naming the same language: ISO 639-2/B (used by Jellyfin), 639-2/T and 639-1
    private static readonly string[][] _aliases =
    [
        ["fre", "fra", "fr"], ["eng", "en"], ["ger", "deu", "de"], ["spa", "es"], ["ita", "it"], ["por", "pt"],
        ["dut", "nld", "nl"], ["jpn", "ja"], ["kor", "ko"], ["chi", "zho", "zh"], ["rus", "ru"], ["ara", "ar"],
        ["swe", "sv"], ["nor", "no", "nob", "nb"], ["dan", "da"], ["fin", "fi"], ["pol", "pl"], ["cze", "ces", "cs"],
        ["slo", "slk", "sk"], ["hun", "hu"], ["rum", "ron", "ro"], ["gre", "ell", "el"], ["tur", "tr"], ["heb", "he"],
        ["ukr", "uk"], ["per", "fas", "fa"], ["ice", "isl", "is"], ["hin", "hi"], ["vie", "vi"], ["tha", "th"],
    ];

    private static readonly Dictionary<string, string> _canonical = _aliases
        .SelectMany(codes => codes.Select(code => (code, codes[0])))
        .ToDictionary(pair => pair.code, pair => pair.Item2, StringComparer.Ordinal);

    /// <summary>"fra", "fr", "fr-CA" → "fre". Unknown language: "und".</summary>
    public static string NormalizeLanguage(string? language)
    {
        var code = (language ?? string.Empty).Trim().ToLowerInvariant().Split('-', '_')[0];
        return code.Length == 0 ? "und" : _canonical.GetValueOrDefault(code, code);
    }

    /// <summary>Splits the plugin setting and adds the metadata language of the server.</summary>
    public static IReadOnlyList<string> PreferredLanguages(string? setting, string? serverLanguage) =>
        [.. (setting ?? string.Empty)
            .Split([',', ';', ' '], StringSplitOptions.RemoveEmptyEntries)
            .Append(serverLanguage)
            .Select(NormalizeLanguage)
            .Where(language => language != "und")
            .Distinct()];

    /// <summary>
    /// The usable tracks, best first. Forced tracks come last whatever their language: they only
    /// hold the few lines spoken in a foreign language.
    /// </summary>
    public static IReadOnlyList<MediaStream> Rank(IEnumerable<MediaStream> streams, IReadOnlyList<string> preferredLanguages)
    {
        int LanguageRank(MediaStream stream)
        {
            var language = NormalizeLanguage(stream.Language);
            for (var i = 0; i < preferredLanguages.Count; i++)
            {
                if (preferredLanguages[i] == language)
                {
                    return i;
                }
            }

            return preferredLanguages.Count;
        }

        return [.. streams
            .Where(IsText)
            .OrderBy(IsForced)
            .ThenBy(LanguageRank)
            .ThenBy(stream => stream.IsHearingImpaired)
            .ThenBy(stream => !stream.IsExternal) // much faster to read
            .ThenBy(stream => stream.Index)];
    }

    /// <summary>Whether the track holds text (and not images) in a format that can be read.</summary>
    public static bool IsText(MediaStream stream)
    {
        if (stream.Type != MediaStreamType.Subtitle)
        {
            return false;
        }

        return stream.IsExternal
            ? SubtitleParser.IsSupported(Path.GetExtension(stream.Path))
            : stream.Codec?.ToLowerInvariant() is "srt" or "subrip" or "ass" or "ssa" or "webvtt" or "vtt" or "mov_text" or "text";
    }

    private static bool IsForced(MediaStream stream) =>
        stream.IsForced
        || (stream.Title is { } title
            && (title.Contains("forced", StringComparison.OrdinalIgnoreCase)
                || title.Contains("forcé", StringComparison.OrdinalIgnoreCase)));
}
