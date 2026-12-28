using System.Globalization;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;

namespace Lantern.Server.Subtitles;

/// <summary>One line of dialogue, on a single line of plain text.</summary>
public readonly record struct SubtitleCue(long StartTicks, long EndTicks, string Text);

/// <summary>Turns SubRip, WebVTT and (Advanced) SubStation Alpha files into plain text cues.</summary>
public static partial class SubtitleParser
{
    /// <summary>Longest text of one line, formatting blocks and drawings excluded.</summary>
    internal const int MaxCueLength = 4 * 1024;

    /// <summary>Most lines read from one file, before repetitions are merged.</summary>
    internal const int MaxCues = 100_000;

    // A safety net: every expression below runs in linear time on a line of MaxCueLength
    private const int RegexTimeout = 1000;

    private static readonly string[] _lineBreaks = ["\r\n", "\n", "\r"];

    static SubtitleParser()
    {
        // Windows-1252, which .NET does not know by default
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    /// <summary>Whether this file extension (with its dot) is one of the supported formats.</summary>
    public static bool IsSupported(string? extension) =>
        extension?.ToLowerInvariant() is ".srt" or ".vtt" or ".ass" or ".ssa";

    /// <exception cref="InvalidDataException">A line takes too long to read.</exception>
    public static IReadOnlyList<SubtitleCue> Parse(string content, string extension, CancellationToken cancellationToken = default)
    {
        var cues = extension.ToLowerInvariant() is ".ass" or ".ssa"
            ? ParseAss(content, cancellationToken)
            : ParseTimedBlocks(content, cancellationToken);
        try
        {
            return Deduplicate(cues.Take(MaxCues).OrderBy(cue => cue.StartTicks));
        }
        catch (RegexMatchTimeoutException e)
        {
            throw new InvalidDataException("Subtitle content too complex to read", e);
        }
    }

    /// <summary>
    /// Decodes a subtitle file: byte order mark, else UTF-8, else Windows-1252 as used by many
    /// older French files.
    /// </summary>
    public static string Decode(byte[] bytes)
    {
        try
        {
            using var reader = new StreamReader(
                new MemoryStream(bytes),
                new UTF8Encoding(false, throwOnInvalidBytes: true),
                detectEncodingFromByteOrderMarks: true);
            return reader.ReadToEnd();
        }
        catch (DecoderFallbackException)
        {
            return Encoding.GetEncoding(1252).GetString(bytes);
        }
    }

    /// <summary>SubRip and WebVTT: a timing line, then text up to the next blank line.</summary>
    private static IEnumerable<SubtitleCue> ParseTimedBlocks(string content, CancellationToken cancellationToken)
    {
        var lines = content.Split(_lineBreaks, StringSplitOptions.None);
        var text = new List<string>();
        for (var i = 0; i < lines.Length; i++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var timing = TimingLine().Match(lines[i]);
            if (!timing.Success)
            {
                continue;
            }

            text.Clear();
            while (i + 1 < lines.Length && !string.IsNullOrWhiteSpace(lines[i + 1]) && !TimingLine().IsMatch(lines[i + 1]))
            {
                text.Add(lines[++i]);
            }

            // Blank line missing between two cues: the last line read is the number of the next one
            if (i + 1 < lines.Length && TimingLine().IsMatch(lines[i + 1])
                && text.Count > 0 && text[^1].Trim().All(char.IsAsciiDigit))
            {
                text.RemoveAt(text.Count - 1);
            }

            var cue = MakeCue(ParseTime(timing.Groups[1].Value), ParseTime(timing.Groups[2].Value), string.Join('\n', text));
            if (cue is not null)
            {
                yield return cue.Value;
            }
        }
    }

    private static IEnumerable<SubtitleCue> ParseAss(string content, CancellationToken cancellationToken)
    {
        // The usual layout, replaced by the "Format:" line of the [Events] section
        string[] columns = ["layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text"];
        var start = Array.IndexOf(columns, "start");
        var end = Array.IndexOf(columns, "end");
        var inEvents = false;
        foreach (var raw in content.Split(_lineBreaks, StringSplitOptions.None))
        {
            cancellationToken.ThrowIfCancellationRequested();
            var line = raw.Trim();
            if (line.StartsWith('['))
            {
                inEvents = line.Equals("[Events]", StringComparison.OrdinalIgnoreCase);
            }
            else if (inEvents && line.StartsWith("Format:", StringComparison.OrdinalIgnoreCase))
            {
                columns = [.. line["Format:".Length..].Split(',').Select(column => column.Trim().ToLowerInvariant())];
                start = Array.IndexOf(columns, "start");
                end = Array.IndexOf(columns, "end");
            }
            else if (inEvents && line.StartsWith("Dialogue:", StringComparison.OrdinalIgnoreCase))
            {
                // The text comes last and may contain commas
                var fields = line["Dialogue:".Length..].Split(',', columns.Length);
                if (fields.Length != columns.Length || start < 0 || end < 0)
                {
                    continue;
                }

                var text = RemoveBlocks(RemoveDrawings(fields[^1]), "{");
                var cue = MakeCue(ParseTime(fields[start]), ParseTime(fields[end]), text);
                if (cue is not null)
                {
                    yield return cue.Value;
                }
            }
        }
    }

    private static SubtitleCue? MakeCue(long? start, long? end, string text)
    {
        var clean = CleanText(text);
        return start is null || end is null || clean.Length == 0
            ? null
            : new SubtitleCue(start.Value, Math.Max(start.Value, end.Value), clean);
    }

    /// <summary>Removes the formatting and puts the text on one line.</summary>
    public static string CleanText(string text)
    {
        text = Truncate(RemoveBlocks(RemoveDrawings(text), "{\\"));
        text = AssBreak().Replace(text, " ");
        text = Tag().Replace(text, string.Empty);
        text = WebUtility.HtmlDecode(text);
        // Zero-width characters and direction marks would split words in the index
        text = Invisible().Replace(text, string.Empty);
        return Whitespace().Replace(text, " ").Trim();
    }

    /// <summary>
    /// The first "{...}" block from <paramref name="from"/> that begins with <paramref name="opening"/>. When
    /// this one is not closed, neither are the next ones: the callers stay linear.
    /// </summary>
    private static bool NextBlock(string text, int from, string opening, out int open, out int close)
    {
        open = text.IndexOf(opening, from, StringComparison.Ordinal);
        close = open < 0 ? -1 : text.IndexOf('}', open + 1);
        return close >= 0;
    }

    private static string RemoveBlocks(string text, string opening)
    {
        var result = new StringBuilder(text.Length);
        var copied = 0;
        while (NextBlock(text, copied, opening, out var open, out var close))
        {
            result.Append(text, copied, open - copied);
            copied = close + 1;
        }

        return result.Append(text, copied, text.Length - copied).ToString();
    }

    /// <summary>
    /// Replaces the vector drawings with a space: from a {\p1} block to the next {\p0} one, or to the end.
    /// Written by hand: a regular expression takes cubic time on unclosed blocks.
    /// </summary>
    private static string RemoveDrawings(string text)
    {
        var result = new StringBuilder(text.Length);
        var copied = 0;
        var from = 0;
        while (NextBlock(text, from, "{", out var open, out var close))
        {
            from = close + 1;
            if (!StartsDrawing(text.AsSpan(open, close - open)))
            {
                continue;
            }

            var end = text.Length;
            while (NextBlock(text, from, "{", out var next, out var nextClose))
            {
                if (text.AsSpan(next, nextClose - next).Contains(@"\p0", StringComparison.Ordinal))
                {
                    end = next;
                    break;
                }

                from = nextClose + 1;
            }

            result.Append(text, copied, open - copied).Append(' ');
            copied = from = end;
        }

        return result.Append(text, copied, text.Length - copied).ToString();
    }

    /// <summary>Whether the block holds \p1 to \p9.</summary>
    private static bool StartsDrawing(ReadOnlySpan<char> block)
    {
        for (var at = block.IndexOf(@"\p"); at >= 0; at = block.IndexOf(@"\p"))
        {
            block = block[(at + 2)..];
            if (block.Length > 0 && block[0] is >= '1' and <= '9')
            {
                return true;
            }
        }

        return false;
    }

    private static string Truncate(string text) =>
        text.Length <= MaxCueLength
            ? text
            : text[..(char.IsHighSurrogate(text[MaxCueLength - 1]) ? MaxCueLength - 1 : MaxCueLength)];

    /// <summary>"01:02:03,456", "02:03.456" (WebVTT) or "1:02:03.45" (SubStation Alpha).</summary>
    private static long? ParseTime(string value)
    {
        var match = Time().Match(value);
        if (!match.Success)
        {
            return null;
        }

        static long Number(string digits) => digits.Length == 0 ? 0 : long.Parse(digits, CultureInfo.InvariantCulture);
        var seconds = (((Number(match.Groups[1].Value) * 60) + Number(match.Groups[2].Value)) * 60) + Number(match.Groups[3].Value);
        var milliseconds = Number(match.Groups[4].Value.PadRight(3, '0'));
        return (seconds * TimeSpan.TicksPerSecond) + (milliseconds * TimeSpan.TicksPerMillisecond);
    }

    /// <summary>
    /// Merges the repetitions of a line: SubStation Alpha files draw the same text several times
    /// (outline, shadow, karaoke).
    /// </summary>
    private static List<SubtitleCue> Deduplicate(IEnumerable<SubtitleCue> cues)
    {
        var result = new List<SubtitleCue>();
        var last = new Dictionary<string, int>(StringComparer.Ordinal);
        foreach (var cue in cues)
        {
            if (last.TryGetValue(cue.Text, out var index) && cue.StartTicks <= result[index].EndTicks)
            {
                result[index] = result[index] with { EndTicks = Math.Max(result[index].EndTicks, cue.EndTicks) };
                continue;
            }

            last[cue.Text] = result.Count;
            result.Add(cue);
        }

        return result;
    }

    [GeneratedRegex(@"^\s*((?:\d{1,3}:)?\d{1,2}:\d{1,2}[.,]\d{1,3})\s*-->\s*((?:\d{1,3}:)?\d{1,2}:\d{1,2}[.,]\d{1,3})", RegexOptions.None, RegexTimeout)]
    private static partial Regex TimingLine();

    [GeneratedRegex(@"^\s*(?:(\d{1,3}):)?(\d{1,2}):(\d{1,2})[.,](\d{1,3})\s*$", RegexOptions.None, RegexTimeout)]
    private static partial Regex Time();

    [GeneratedRegex(@"\\[Nnh]", RegexOptions.None, RegexTimeout)]
    private static partial Regex AssBreak();

    /// <summary>HTML and WebVTT tags, including karaoke timestamps. Not "&lt;3" nor "a &lt; b".</summary>
    [GeneratedRegex(@"</?[a-zA-Z][^<>]*>|</>|<\d[\d:.]*>", RegexOptions.None, RegexTimeout)]
    private static partial Regex Tag();

    [GeneratedRegex(@"[\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF\u00AD]", RegexOptions.None, RegexTimeout)]
    private static partial Regex Invisible();

    [GeneratedRegex(@"\s+", RegexOptions.None, RegexTimeout)]
    private static partial Regex Whitespace();
}
