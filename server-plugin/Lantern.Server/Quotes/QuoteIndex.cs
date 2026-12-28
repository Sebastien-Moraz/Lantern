using System.Globalization;
using System.Text;
using Lantern.Server.Subtitles;
using Microsoft.Data.Sqlite;

namespace Lantern.Server.Quotes;

/// <summary>A line found by a search.</summary>
public readonly record struct QuoteHit(Guid ItemId, long StartTicks, long EndTicks, string Text, string Language);

/// <summary>What was indexed for an item, to skip it as long as nothing changed.</summary>
public readonly record struct IndexedState(long DateModifiedTicks, string Signature, string Language);

/// <summary>The SQLite full-text index of the subtitles.</summary>
public sealed class QuoteIndex
{
    // The rowid of a line is "item number << 20 | line number": the lines of an item are contiguous
    // and can be replaced without another index.
    private const int LineBits = 20;

    // What one search may ask for: what a user types is much shorter
    private const int MaxQueryLength = 200;
    private const int MaxWords = 12;
    private const int MinPrefixLength = 2;

    private readonly string _path;
    private readonly string _connectionString;
    private readonly Lock _initLock = new();
    private bool _ready;

    public QuoteIndex(string path)
    {
        _path = path;
        _connectionString = new SqliteConnectionStringBuilder { DataSource = path, DefaultTimeout = 30 }.ToString();
    }

    /// <summary>Most rows one search reads, hidden items included.</summary>
    internal int MaxRowsExamined { get; init; } = 20_000;

    public (long Items, long Lines) Count()
    {
        using var connection = Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT COUNT(*), COALESCE(SUM(line_count), 0) FROM items WHERE line_count > 0";
        using var reader = command.ExecuteReader();
        reader.Read();
        return (reader.GetInt64(0), reader.GetInt64(1));
    }

    public IndexedState? GetState(Guid itemId)
    {
        using var connection = Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT date_modified_ticks, signature, language FROM items WHERE item_id = $item";
        command.Parameters.AddWithValue("$item", Key(itemId));
        using var reader = command.ExecuteReader();
        return reader.Read() ? new IndexedState(reader.GetInt64(0), reader.GetString(1), reader.GetString(2)) : null;
    }

    /// <summary>Replaces the lines of an item. No line: the item is only remembered as checked.</summary>
    public void Replace(Guid itemId, IndexedState state, IReadOnlyList<SubtitleCue> cues)
    {
        var count = Math.Min(cues.Count, 1 << LineBits);
        using var connection = Open();
        using var transaction = connection.BeginTransaction();

        using var upsert = connection.CreateCommand();
        upsert.CommandText = """
            INSERT INTO items (item_id, date_modified_ticks, signature, language, line_count)
            VALUES ($item, $date, $signature, $language, $count)
            ON CONFLICT (item_id) DO UPDATE SET date_modified_ticks = excluded.date_modified_ticks,
                signature = excluded.signature, language = excluded.language, line_count = excluded.line_count
            RETURNING id
            """;
        upsert.Parameters.AddWithValue("$item", Key(itemId));
        upsert.Parameters.AddWithValue("$date", state.DateModifiedTicks);
        upsert.Parameters.AddWithValue("$signature", state.Signature);
        upsert.Parameters.AddWithValue("$language", state.Language);
        upsert.Parameters.AddWithValue("$count", count);
        var first = (long)upsert.ExecuteScalar()! << LineBits;
        DeleteLines(connection, first);

        using var insert = connection.CreateCommand();
        insert.CommandText = "INSERT INTO lines (rowid, text, start_ticks, end_ticks) VALUES ($row, $text, $start, $end)";
        var row = insert.Parameters.Add("$row", SqliteType.Integer);
        var text = insert.Parameters.Add("$text", SqliteType.Text);
        var start = insert.Parameters.Add("$start", SqliteType.Integer);
        var end = insert.Parameters.Add("$end", SqliteType.Integer);
        for (var i = 0; i < count; i++)
        {
            row.Value = first + i;
            text.Value = cues[i].Text;
            start.Value = cues[i].StartTicks;
            end.Value = cues[i].EndTicks;
            insert.ExecuteNonQuery();
        }

        transaction.Commit();
    }

    /// <summary>Forgets the items that are no longer in the library.</summary>
    public int RemoveMissing(IReadOnlySet<Guid> existing)
    {
        using var connection = Open();
        var missing = new List<long>();
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "SELECT id, item_id FROM items";
            using var reader = command.ExecuteReader();
            while (reader.Read())
            {
                if (!existing.Contains(Guid.ParseExact(reader.GetString(1), "N")))
                {
                    missing.Add(reader.GetInt64(0));
                }
            }
        }

        foreach (var id in missing)
        {
            using var transaction = connection.BeginTransaction();
            DeleteLines(connection, id << LineBits);
            using var command = connection.CreateCommand();
            command.CommandText = "DELETE FROM items WHERE id = $id";
            command.Parameters.AddWithValue("$id", id);
            command.ExecuteNonQuery();
            transaction.Commit();
        }

        return missing.Count;
    }

    /// <summary>
    /// The best lines first: those containing the exact phrase, then those containing every word.
    /// </summary>
    /// <param name="isVisible">Whether the user may see this item; asked once per item.</param>
    public IReadOnlyList<QuoteHit> Search(string query, int limit, Func<Guid, bool> isVisible, CancellationToken cancellationToken)
    {
        var results = new List<QuoteHit>();
        var seen = new HashSet<long>();
        var visible = new Dictionary<Guid, bool>();
        cancellationToken.ThrowIfCancellationRequested();
        using var connection = Open();
        // Also stops SQLite while it looks for the next row or ranks them (SqliteCommand.Cancel does nothing)
        using var interrupt = cancellationToken.Register(() => SQLitePCL.raw.sqlite3_interrupt(connection.Handle));
        var examined = 0;
        var expressions = MatchExpressions(query);
        // Ranking a single word only favours the short lines, and takes seconds on a word that is
        // everywhere ("je"): in that case the lines come in the order of the index
        var order = expressions.Count > 1 ? "rank" : "rowid";
        try
        {
            foreach (var expression in expressions)
            {
                cancellationToken.ThrowIfCancellationRequested();
                using var command = connection.CreateCommand();
                command.CommandText = $"""
                    SELECT lines.rowid, items.item_id, lines.start_ticks, lines.end_ticks, lines.text, items.language
                    FROM lines JOIN items ON items.id = lines.rowid >> {LineBits}
                    WHERE lines MATCH $query ORDER BY lines.{order}
                    """;
                command.Parameters.AddWithValue("$query", expression);
                using var reader = command.ExecuteReader();
                // Read row by row: how many are hidden from this user is not known in advance
                while (results.Count < limit && examined < MaxRowsExamined && reader.Read())
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    examined++;
                    var itemId = Guid.ParseExact(reader.GetString(1), "N");
                    if (!visible.TryGetValue(itemId, out var allowed))
                    {
                        visible[itemId] = allowed = isVisible(itemId);
                    }

                    if (allowed && seen.Add(reader.GetInt64(0)))
                    {
                        results.Add(new QuoteHit(itemId, reader.GetInt64(2), reader.GetInt64(3), reader.GetString(4), reader.GetString(5)));
                    }
                }

                if (results.Count >= limit || examined >= MaxRowsExamined)
                {
                    break;
                }
            }
        }
        catch (SqliteException e) when (e.SqliteErrorCode == SQLitePCL.raw.SQLITE_INTERRUPT && cancellationToken.IsCancellationRequested)
        {
            throw new OperationCanceledException("Search cancelled", e, cancellationToken);
        }

        return results;
    }

    /// <summary>
    /// The FTS5 queries to try, in order. Every word is quoted, so that nothing typed by the user is
    /// taken for the query syntax. The last word may be incomplete: the search runs while typing. A single
    /// letter is not completed, as it would match much of the index.
    /// </summary>
    internal static IReadOnlyList<string> MatchExpressions(string query)
    {
        var words = Words(query);
        if (words.Count == 0)
        {
            return [];
        }

        var last = words.Count - 1;
        var prefix = words[last].EnumerateRunes().Count() >= MinPrefixLength;
        var all = string.Join(" AND ", words.Select((word, i) => Term(word, prefix && i == last)));
        return words.Count == 1 ? [all] : [$"\"{string.Join(' ', words)}\"{(prefix ? " *" : string.Empty)}", all];
    }

    /// <summary>One word; the "oe" and "œ" spellings are equivalent (the tokenizer does not know it).</summary>
    private static string Term(string word, bool prefix)
    {
        var end = prefix ? " *" : string.Empty;
        var split = word.Replace("œ", "oe", StringComparison.OrdinalIgnoreCase);
        var joined = split.Replace("oe", "œ", StringComparison.OrdinalIgnoreCase);
        return split == joined ? $"\"{word}\"{end}" : $"(\"{split}\"{end} OR \"{joined}\"{end})";
    }

    /// <summary>Splits like the unicode61 tokenizer: runs of letters and digits.</summary>
    private static List<string> Words(string query)
    {
        query = query[..Math.Min(query.Length, MaxQueryLength)];
        var words = new List<string>();
        var word = new StringBuilder();
        // Lone surrogates cannot be normalized, and are not part of a word anyway
        var valid = new string([.. query.EnumerateRunes().Where(rune => rune != Rune.ReplacementChar).SelectMany(rune => rune.ToString())]);
        foreach (var rune in valid.Normalize(NormalizationForm.FormC).EnumerateRunes())
        {
            if (Rune.IsLetterOrDigit(rune) || Rune.GetUnicodeCategory(rune) is UnicodeCategory.NonSpacingMark)
            {
                word.Append(rune.ToString());
            }
            else if (word.Length > 0)
            {
                words.Add(word.ToString());
                word.Clear();
            }
        }

        if (word.Length > 0)
        {
            words.Add(word.ToString());
        }

        return words.Count > MaxWords ? words[..MaxWords] : words;
    }

    private static string Key(Guid itemId) => itemId.ToString("N", CultureInfo.InvariantCulture);

    private static void DeleteLines(SqliteConnection connection, long first)
    {
        using var command = connection.CreateCommand();
        command.CommandText = "DELETE FROM lines WHERE rowid BETWEEN $first AND $last";
        command.Parameters.AddWithValue("$first", first);
        command.Parameters.AddWithValue("$last", first + (1 << LineBits) - 1);
        command.ExecuteNonQuery();
    }

    private SqliteConnection Open()
    {
        lock (_initLock)
        {
            if (!_ready)
            {
                Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
                using var connection = Connect();
                Execute(connection, """
                    PRAGMA journal_mode = WAL;
                    CREATE TABLE IF NOT EXISTS items (
                        id INTEGER PRIMARY KEY,
                        item_id TEXT NOT NULL UNIQUE,
                        date_modified_ticks INTEGER NOT NULL,
                        signature TEXT NOT NULL,
                        language TEXT NOT NULL,
                        line_count INTEGER NOT NULL
                    );
                    CREATE VIRTUAL TABLE IF NOT EXISTS lines USING fts5(
                        text, start_ticks UNINDEXED, end_ticks UNINDEXED,
                        tokenize = 'unicode61 remove_diacritics 2'
                    );
                    """);
                _ready = true;
            }
        }

        return Connect();
    }

    private SqliteConnection Connect()
    {
        var connection = new SqliteConnection(_connectionString);
        try
        {
            connection.Open();
            Execute(connection, "PRAGMA busy_timeout = 30000; PRAGMA synchronous = NORMAL;");
            return connection;
        }
        catch
        {
            connection.Dispose();
            throw;
        }
    }

    private static void Execute(SqliteConnection connection, string sql)
    {
        using var command = connection.CreateCommand();
        command.CommandText = sql;
        command.ExecuteNonQuery();
    }
}
