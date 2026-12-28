namespace Lantern.Server.Subtitles;

/// <summary>Tells how long a reader must rest to stay under an average rate. Unused time is not saved up.</summary>
internal sealed class RateLimiter(long bytesPerSecond)
{
    private long _bytes;
    private TimeSpan _last;
    private TimeSpan _due;

    /// <param name="totalBytes">Everything read since the start.</param>
    /// <param name="now">The time since the start.</param>
    public TimeSpan Rest(long totalBytes, TimeSpan now)
    {
        if (bytesPerSecond <= 0)
        {
            return TimeSpan.Zero;
        }

        _due = (_due > _last ? _due : _last) + TimeSpan.FromSeconds((double)(totalBytes - _bytes) / bytesPerSecond);
        _bytes = totalBytes;
        _last = now;
        return _due > now ? _due - now : TimeSpan.Zero;
    }
}
