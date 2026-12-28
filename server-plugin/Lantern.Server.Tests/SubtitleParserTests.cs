using System.Diagnostics;
using System.Text;
using Lantern.Server.Subtitles;

namespace Lantern.Server.Tests;

public class SubtitleParserTests
{
    [Fact]
    public void ParsesSubRip()
    {
        const string Srt = "1\r\n01:54:12,000 --> 01:54:15,500\r\n<i>Non.</i>\r\n{\\an8}Je suis   ton père.\r\n\r\n"
            + "2\r\n01:54:16,000 --> 01:54:17,000\r\n<font color=\"#fff\"></font>\r\n\r\n"
            + "3\r\n01:54:18,000 --> 01:54:19,000\r\nI <3 you &amp; me\r\n";
        Assert.Equal(
            [
                new SubtitleCue(68520000000, 68555000000, "Non. Je suis ton père."),
                new SubtitleCue(68580000000, 68590000000, "I <3 you & me"),
            ],
            SubtitleParser.Parse(Srt, ".srt"));
    }

    [Fact]
    public void ToleratesMissingBlankLineBetweenCues()
    {
        const string Srt = "1\n00:00:01,000 --> 00:00:02,000\nUn\n2\n00:00:03,000 --> 00:00:04,000\n1984\n";
        Assert.Equal(["Un", "1984"], SubtitleParser.Parse(Srt, ".SRT").Select(cue => cue.Text));
    }

    [Fact]
    public void ParsesWebVtt()
    {
        const string Vtt = "WEBVTT\n\nNOTE a comment\n\nSTYLE\n::cue { color: red }\n\nintro\n"
            + "00:01.500 --> 00:02.000 align:start\n<v Luke>No<00:01.700><c.big> way</c>\n";
        Assert.Equal([new SubtitleCue(15000000, 20000000, "No way")], SubtitleParser.Parse(Vtt, ".vtt"));
    }

    [Fact]
    public void ParsesSubStationAlpha()
    {
        const string Ass = """
            [Script Info]
            Title: x
            [Events]
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
            Dialogue: 0,0:00:05.00,0:00:06.50,Default,,0,0,0,,{\pos(1,2)}Bonjour,\Nle monde
            Dialogue: 1,0:00:05.00,0:00:07.00,Default,,0,0,0,,Bonjour,\Nle monde
            Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\p1}m 0 0 l 10 10{\p0}
            Comment: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,Not shown
            """;
        Assert.Equal([new SubtitleCue(50000000, 70000000, "Bonjour, le monde")], SubtitleParser.Parse(Ass, ".ass"));
    }

    [Fact]
    public void DecodesUtf8Utf16AndWindows1252()
    {
        _ = SubtitleParser.IsSupported(".srt");
        Assert.Equal("père", SubtitleParser.Decode(Encoding.UTF8.GetBytes("père")));
        Assert.Equal("père", SubtitleParser.Decode([.. Encoding.UTF8.Preamble, .. Encoding.UTF8.GetBytes("père")]));
        Assert.Equal("père", SubtitleParser.Decode([.. Encoding.Unicode.Preamble, .. Encoding.Unicode.GetBytes("père")]));
        Assert.Equal("père", SubtitleParser.Decode([0x70, 0xE8, 0x72, 0x65]));
    }

    [Theory]
    [InlineData(@"{\p1", ".ass")]
    [InlineData(@"{\p1", ".srt")]
    [InlineData(@"{\p1}{", ".ass")]
    [InlineData(@"{\p1}{\p", ".srt")]
    [InlineData("{", ".ass")]
    [InlineData(@"{\", ".srt")]
    public void ReadsUnclosedDrawingTagsQuickly(string tag, string extension)
    {
        var text = string.Concat(Enumerable.Repeat(tag, (64 * 1024 / tag.Length) + 1));
        var content = extension == ".ass"
            ? "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,," + text
            : "1\n00:00:01,000 --> 00:00:02,000\n" + text;
        var watch = Stopwatch.StartNew();
        var cues = SubtitleParser.Parse(content, extension);
        Assert.True(watch.Elapsed < TimeSpan.FromMilliseconds(500), $"parsed in {watch.Elapsed}");
        Assert.All(cues, cue => Assert.True(cue.Text.Length <= SubtitleParser.MaxCueLength));
    }

    [Theory]
    [InlineData(@"a{\p1}m 0 0{\p0}b", "a b")]
    [InlineData(@"a{\p1}m 0 0", "a")]
    [InlineData(@"a{\p4}x{\i1}y{\p0\p1}z{\p0}b", "a b")]
    [InlineData(@"a{\pos(1,2)}b{\p0}c", "abc")]
    [InlineData(@"a {note} {{\an8}b {open", "a {note} {b {open")]
    public void RemovesDrawingsAndOverrides(string text, string expected) => Assert.Equal(expected, SubtitleParser.CleanText(text));

    [Fact]
    public void CutsLongLinesAfterTheFormatting()
    {
        var drawing = @"{\p1}" + new string('m', 10_000) + @"{\p0}";
        Assert.Equal("end", SubtitleParser.CleanText(drawing + "end"));
        Assert.Equal(SubtitleParser.MaxCueLength, SubtitleParser.CleanText(new string('a', 10_000)).Length);
        var emoji = SubtitleParser.CleanText("a" + string.Concat(Enumerable.Repeat("\U0001F602", 3000)));
        Assert.Equal(SubtitleParser.MaxCueLength - 1, emoji.Length);
    }

    [Fact]
    public void ReadsALimitedNumberOfLines()
    {
        var content = new StringBuilder();
        for (var i = 0; i <= SubtitleParser.MaxCues; i++)
        {
            content.Append("00:00:01.000 --> 00:00:02.000\n").Append(i).Append("x\n\n");
        }

        Assert.Equal(SubtitleParser.MaxCues, SubtitleParser.Parse(content.ToString(), ".vtt").Count);
    }

    [Theory]
    [InlineData(".srt", "1\n00:00:01,000 --> 00:00:02,000\nUn\n")]
    [InlineData(".ass", "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Un")]
    public void CanBeCancelled(string extension, string content) =>
        Assert.Throws<OperationCanceledException>(() => SubtitleParser.Parse(content, extension, new CancellationToken(true)));
}
