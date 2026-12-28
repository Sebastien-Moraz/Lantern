namespace Lantern.Server.Api;

/// <summary>Keeps one user, or all of them together, from taking too much of the server.</summary>
public sealed class RequestLimiter(TimeProvider time)
{
    internal const int MaxSearches = 8;
    internal const int MaxSearchesPerUser = 3;
    internal const int MaxEventsPerSecond = 5;

    private static readonly TimeSpan _eventWindow = TimeSpan.FromSeconds(1);

    private readonly Lock _lock = new();
    private readonly Dictionary<Guid, int> _searches = [];
    private readonly Dictionary<Guid, Queue<long>> _events = [];
    private int _total;

    /// <summary>A place for one quote search, to dispose when it is over; null when there is none left.</summary>
    public IDisposable? TryStartSearch(Guid userId)
    {
        lock (_lock)
        {
            var own = _searches.GetValueOrDefault(userId);
            if (_total >= MaxSearches || own >= MaxSearchesPerUser)
            {
                return null;
            }

            _searches[userId] = own + 1;
            _total++;
            return new Search(this, userId);
        }
    }

    /// <summary>Whether this user may send one more SyncPlay event now. Refused ones are not counted.</summary>
    public bool TryAcceptEvent(Guid userId)
    {
        lock (_lock)
        {
            if (!_events.TryGetValue(userId, out var recent))
            {
                _events[userId] = recent = new Queue<long>();
            }

            var now = time.GetTimestamp();
            while (recent.TryPeek(out var oldest) && time.GetElapsedTime(oldest, now) >= _eventWindow)
            {
                recent.Dequeue();
            }

            if (recent.Count >= MaxEventsPerSecond)
            {
                return false;
            }

            recent.Enqueue(now);
            return true;
        }
    }

    private void End(Guid userId)
    {
        lock (_lock)
        {
            _total--;
            if (--_searches[userId] == 0)
            {
                _searches.Remove(userId);
            }
        }
    }

    private sealed class Search(RequestLimiter owner, Guid userId) : IDisposable
    {
        private bool _ended;

        public void Dispose()
        {
            if (!_ended)
            {
                _ended = true;
                owner.End(userId);
            }
        }
    }
}
