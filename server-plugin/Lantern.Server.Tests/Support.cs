using System.Diagnostics;
using Lantern.Server.Subtitles;
using MediaBrowser.Controller.Session;
using MediaBrowser.Model.Dto;
using MediaBrowser.Model.Session;
using Microsoft.Data.Sqlite;
using Microsoft.Extensions.Logging.Abstractions;
using NSubstitute;

[assembly: System.Runtime.Versioning.SupportedOSPlatform("linux")]

namespace Lantern.Server.Tests;

internal sealed class TempFolder : IDisposable
{
    public string Path { get; } = Directory.CreateTempSubdirectory("lantern-test-").FullName;

    public void Dispose()
    {
        SqliteConnection.ClearAllPools();
        Directory.Delete(Path, recursive: true);
    }

    /// <summary>Writes a shell script that stands in for ffmpeg.</summary>
    public string Script(string body)
    {
        var path = System.IO.Path.Combine(Path, "ffmpeg.sh");
        File.WriteAllText(path, "#!/bin/sh\n" + body + "\n");
        File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        return path;
    }
}

/// <summary>A server with one player, whose state the test chooses.</summary>
internal sealed class FakePlayback
{
    private readonly SessionInfo _session;

    public FakePlayback()
    {
        var sessions = Substitute.For<ISessionManager>();
        _session = new SessionInfo(sessions, NullLogger.Instance);
        sessions.Sessions.Returns([_session]);
        Monitor = new PlaybackMonitor(sessions, NullLogger<PlaybackMonitor>.Instance) { PollInterval = TimeSpan.FromMilliseconds(20) };
    }

    public PlaybackMonitor Monitor { get; }

    public void Play(bool paused = false)
    {
        _session.PlayState = new PlayerStateInfo { IsPaused = paused };
        _session.NowPlayingItem = new BaseItemDto();
    }

    public void Stop() => _session.NowPlayingItem = null;
}

/// <summary>A test that needs the ffmpeg command, skipped where it is not installed.</summary>
internal sealed class FfmpegFactAttribute : FactAttribute
{
    public FfmpegFactAttribute()
    {
        try
        {
            using var process = Process.Start(new ProcessStartInfo("ffmpeg", "-version") { RedirectStandardOutput = true })!;
            process.StandardOutput.ReadToEnd();
            process.WaitForExit();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            Skip = "ffmpeg is not installed";
        }
    }
}
