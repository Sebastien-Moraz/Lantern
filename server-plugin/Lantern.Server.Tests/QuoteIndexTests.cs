using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;

namespace Lantern.Server.Tests;

public sealed class QuoteIndexTests : IDisposable
{
    private readonly TempFolder _folder = new();
    private readonly QuoteIndex _index;
    private readonly Guid _film = Guid.NewGuid();
    private readonly Guid _other = Guid.NewGuid();

    public QuoteIndexTests()
    {
        _index = new QuoteIndex(Path.Combine(_folder.Path, "lantern", "quotes.db"));
        Put(_film, "Non. Je suis ton père.", "Ton père est un cœur pur, je suis sûr.", "L'été sera chaud");
        Put(_other, "Un autre père");
    }

    public void Dispose() => _folder.Dispose();

    private void Put(Guid id, params string[] lines) => _index.Replace(
        id,
        new IndexedState(1, "s", "fre"),
        [.. lines.Select((text, i) => new SubtitleCue(i * 10, (i * 10) + 5, text))]);

    private string[] Search(string query, int limit = 20, Func<Guid, bool>? isVisible = null) =>
        [.. _index.Search(query, limit, isVisible ?? (_ => true), CancellationToken.None).Select(hit => hit.Text)];

    [Theory]
    [InlineData("je suis ton pere")]
    [InlineData("JE SUIS TON PÈRE")]
    [InlineData("je suis ton pe\u0300re")]
    [InlineData("je suis ton pè")]
    public void IgnoresAccentsAndCase(string query) => Assert.Equal("Non. Je suis ton père.", Search(query)[0]);

    [Fact]
    public void ExactPhraseComesBeforeScatteredWords() =>
        Assert.Equal(["Non. Je suis ton père.", "Ton père est un cœur pur, je suis sûr."], Search("je suis ton père"));

    [Theory]
    [InlineData("coeur pur")]
    [InlineData("cœur pur")]
    [InlineData("COEUR")]
    public void TreatsLigatureAsTwoLetters(string query) => Assert.Single(Search(query));

    [Theory]
    [InlineData("l'été")]
    [InlineData("l’ete")]
    public void SplitsApostrophes(string query) => Assert.Equal(["L'été sera chaud"], Search(query));

    [Theory]
    [InlineData("\"")]
    [InlineData("père\" OR \"x")]
    [InlineData("text:père")]
    [InlineData("NEAR(père)")]
    [InlineData("père *")]
    [InlineData("-- ; ( ) ^ * !!")]
    [InlineData("\ud83d")]
    [InlineData("père\0x")]
    public void NeverFailsOnSpecialCharacters(string query) => Search(query);

    [Fact]
    public void HiddenItemsDoNotUseUpTheLimit()
    {
        var hidden = Guid.NewGuid();
        Put(hidden, [.. Enumerable.Repeat("père", 100)]);
        var asked = 0;
        var texts = Search("père", 1, id =>
        {
            asked++;
            return id == _other;
        });
        Assert.Equal(["Un autre père"], texts);
        Assert.InRange(asked, 1, 3);
    }

    [Fact]
    public void ReplacesCountsAndRemoves()
    {
        Assert.Equal((2, 4), _index.Count());
        Put(_film, "Autre chose");
        Assert.Equal((2, 2), _index.Count());
        Assert.Empty(Search("cœur"));

        Put(_film);
        Assert.Equal((1, 1), _index.Count());
        Assert.NotNull(_index.GetState(_film));

        Assert.Equal(1, _index.RemoveMissing(new HashSet<Guid> { _film }));
        Assert.Null(_index.GetState(_other));
        Assert.Empty(Search("père"));
    }

    [Fact]
    public void KeepsTheIndexWhenReopened()
    {
        var reopened = new QuoteIndex(Path.Combine(_folder.Path, "lantern", "quotes.db"));
        var hit = Assert.Single(reopened.Search("été", 5, _ => true, CancellationToken.None));
        Assert.Equal(new QuoteHit(_film, 20, 25, "L'été sera chaud", "fre"), hit);
    }
}
