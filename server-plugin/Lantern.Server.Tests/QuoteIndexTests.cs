using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using Microsoft.Data.Sqlite;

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

    [Fact]
    public void LimitsTheQuery()
    {
        Assert.Equal(["\"p\""], QuoteIndex.MatchExpressions("p"));
        Assert.Equal(["\"je p\"", "\"je\" AND \"p\""], QuoteIndex.MatchExpressions("je p"));
        Assert.Equal(["\"pè\" *"], QuoteIndex.MatchExpressions("pè"));

        var words = QuoteIndex.MatchExpressions(string.Join(' ', Enumerable.Range(10, 30)))[1];
        Assert.Equal(12, words.Split(" AND ").Length);
        Assert.Equal([$"\"{new string('a', 200)}\" *"], QuoteIndex.MatchExpressions(new string('a', 5000)));
    }

    [Fact]
    public void ReadsALimitedNumberOfRows()
    {
        var index = new QuoteIndex(Path.Combine(_folder.Path, "lantern", "quotes.db")) { MaxRowsExamined = 2 };
        var asked = new List<Guid>();
        Assert.Empty(index.Search("père", 20, id =>
        {
            asked.Add(id);
            return false;
        }, CancellationToken.None));
        Assert.Equal([_film], asked);
    }

    [Fact]
    public void CanBeCancelled()
    {
        using var cancelled = new CancellationTokenSource();
        Assert.ThrowsAny<OperationCanceledException>(() => _index.Search("père", 20, _ =>
        {
            cancelled.Cancel();
            return true;
        }, cancelled.Token));
        Assert.ThrowsAny<OperationCanceledException>(() => _index.Search("père", 20, _ => true, cancelled.Token));
        Assert.NotEmpty(Search("père"));
    }

    [Fact]
    public async Task CancellationInterruptsSqlite()
    {
        // Ranking this many lines takes SQLite long enough to be stopped before it returns the first one
        Put(Guid.NewGuid(), [.. Enumerable.Repeat("je suis là " + string.Join(' ', Enumerable.Repeat("encore", 30)), 100_000)]);
        using var cancelled = new CancellationTokenSource(20);
        var asked = false;
        var thrown = await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => Task.Run(() => _index.Search("je suis", 20, _ => asked = true, cancelled.Token)));
        Assert.IsType<SqliteException>(thrown.InnerException);
        Assert.False(asked);
    }
}
