using Lantern.Server.Subtitles;
using MediaBrowser.Model.Entities;

namespace Lantern.Server.Tests;

public class SubtitleSelectorTests
{
    private static MediaStream Track(int index, string codec, string? language, bool forced = false, string? path = null) => new()
    {
        Type = MediaStreamType.Subtitle, Index = index, Codec = codec, Language = language, IsForced = forced,
        IsExternal = path is not null, Path = path,
    };

    [Theory]
    [InlineData("fra", "fre")]
    [InlineData("fr-CA", "fre")]
    [InlineData("EN", "eng")]
    [InlineData("tlh", "tlh")]
    [InlineData(null, "und")]
    public void NormalizesLanguages(string? language, string expected) =>
        Assert.Equal(expected, SubtitleSelector.NormalizeLanguage(language));

    [Fact]
    public void AddsTheServerLanguage() =>
        Assert.Equal(["fre", "eng", "ger"], SubtitleSelector.PreferredLanguages("fra, eng;fr", "de"));

    [Fact]
    public void RanksByLanguageAndSkipsImages()
    {
        MediaStream[] streams =
        [
            new() { Type = MediaStreamType.Audio, Index = 1, Codec = "ac3", Language = "fre" },
            Track(2, "hdmv_pgs_subtitle", "fre"), Track(3, "pgssub", "fre"), Track(4, "dvdsub", "fre"),
            Track(5, "dvbsub", "fre"), Track(6, "vobsub", "fre"),
            Track(7, "subrip", "fre", forced: true), Track(8, "ass", "spa"), Track(9, "mov_text", "eng"),
            Track(10, "subrip", "fra"), Track(11, "srt", "fre", path: "/m/a.fr.srt"), Track(12, "sub", "fre", path: "/m/a.sub"),
        ];
        Assert.Equal([11, 10, 9, 8, 7], SubtitleSelector.Rank(streams, ["fre", "eng"]).Select(track => track.Index));
    }
}
