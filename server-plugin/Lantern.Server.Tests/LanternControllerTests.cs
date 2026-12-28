using System.Security.Claims;
using System.Text.Json;
using Jellyfin.Database.Implementations.Entities;
using Lantern.Server.Api;
using Lantern.Server.Quotes;
using Lantern.Server.Subtitles;
using Lantern.Server.SyncPlay;
using MediaBrowser.Controller.Entities.Movies;
using MediaBrowser.Controller.Entities.TV;
using MediaBrowser.Controller.Library;
using MediaBrowser.Controller.Session;
using MediaBrowser.Controller.SyncPlay;
using MediaBrowser.Model.Session;
using MediaBrowser.Model.SyncPlay;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Logging.Abstractions;
using NSubstitute;
using NSubstitute.ExceptionExtensions;

namespace Lantern.Server.Tests;

public sealed class LanternControllerTests : IDisposable
{
    private sealed class TestMovie(bool visible) : Movie
    {
        public override bool IsVisibleStandalone(User user) => visible;
    }

    private sealed class TestEpisode : Episode
    {
        public override bool IsVisibleStandalone(User user) => true;
    }

    private readonly TempFolder _folder = new();
    private readonly QuoteIndex _index;
    private readonly ILibraryManager _library = Substitute.For<ILibraryManager>();
    private readonly IUserManager _users = Substitute.For<IUserManager>();
    private readonly ISessionManager _sessions = Substitute.For<ISessionManager>();
    private readonly ISyncPlayManager _syncPlay = Substitute.For<ISyncPlayManager>();
    private readonly User _user = new("Zoé \"Z\"", "x", "y");
    private readonly Guid _group = Guid.NewGuid();
    private readonly FakeTime _time = new();
    private readonly RequestLimiter _limiter;
    private readonly LanternController _controller;

    public LanternControllerTests()
    {
        _index = new QuoteIndex(Path.Combine(_folder.Path, "quotes.db"));
        _users.GetUserById(_user.Id).Returns(_user);
        _limiter = new RequestLimiter(_time);
        _controller = new LanternController(_index, _library, _users, _sessions, _syncPlay, _limiter, NullLogger<LanternController>.Instance);
        SignIn(_user.Id);

        var own = Session("own", "Lantern", _user.Username, _user.Id);
        _sessions.Sessions.Returns(
        [
            own, Session("tv", "Lantern TV", "Ana"), Session("web", "Jellyfin Web", "Ana"),
            Session("stranger", "Lantern", "Bob"), Session("none", null, null),
        ]);
        _syncPlay.GetGroup(own, _group).Returns(
            new GroupInfoDto(_group, "Soirée", GroupStateType.Playing, [_user.Username, "Ana"], DateTime.UtcNow));
    }

    public void Dispose() => _folder.Dispose();

    private void SignIn(Guid userId) => _controller.ControllerContext = new ControllerContext
    {
        HttpContext = new DefaultHttpContext
        {
            User = new ClaimsPrincipal(new ClaimsIdentity(
                [new Claim("Jellyfin-UserId", userId.ToString("N")), new Claim("Jellyfin-DeviceId", "own")])),
        },
    };

    private SessionInfo Session(string id, string? client, string? userName, Guid userId = default) =>
        new(_sessions, NullLogger.Instance) { Id = id, DeviceId = id, Client = client, UserName = userName, UserId = userId };

    private static string Json(ActionResult result)
    {
        var json = Assert.IsType<JsonResult>(result);
        return JsonSerializer.Serialize(json.Value, (JsonSerializerOptions)json.SerializerSettings!);
    }

    private Task<ActionResult> Post(string kind, string? emoji, long? position = 68520000000, string? group = null) =>
        _controller.PostSyncPlayEvent(new SyncPlayEventRequest
        {
            GroupId = group ?? _group.ToString("D"), Kind = kind, Emoji = emoji, PositionTicks = position,
        });

    private List<(string Session, GeneralCommand Command)> Sent() =>
        [.. _sessions.ReceivedCalls()
            .Where(call => call.GetMethodInfo().Name == nameof(ISessionManager.SendGeneralCommand))
            .Select(call => ((string)call.GetArguments()[1]!, (GeneralCommand)call.GetArguments()[2]!))];

    [Fact]
    public void ReportsCapabilities() => Assert.Equal(
        """{"version":"1.1.1","quotes":true,"syncPlay":true,"indexedItems":0,"indexedLines":0}""",
        Json(_controller.GetCapabilities()));

    [Fact]
    public void ReturnsVisibleQuotesOnly()
    {
        var movie = new TestMovie(true) { Id = Guid.NewGuid(), Name = "V", ProductionYear = 1980 };
        var hidden = new TestMovie(false) { Id = Guid.NewGuid(), Name = "Hidden" };
        foreach (var item in new[] { movie, hidden })
        {
            _library.GetItemById(item.Id).Returns(item);
            _index.Replace(item.Id, new IndexedState(1, "s", "fre"), [new SubtitleCue(68520000000, 68550000000, "Je suis ton pere.")]);
        }

        Assert.Equal(
            $$"""{"items":[{"itemId":"{{movie.Id:N}}","name":"V","type":"Movie","seriesName":null,"seriesId":null,"seasonNumber":null,"episodeNumber":null,"year":1980,"startTicks":68520000000,"endTicks":68550000000,"text":"Je suis ton pere.","language":"fre"}]}""",
            Json(_controller.GetQuotes("père")));
    }

    [Fact]
    public void DescribesEpisodesAndClampsTheLimit()
    {
        var episode = new TestEpisode
        {
            Id = Guid.NewGuid(), Name = "Pilot", SeriesName = "Show", SeriesId = Guid.NewGuid(), ParentIndexNumber = 1, IndexNumber = 2,
        };
        _library.GetItemById(episode.Id).Returns(episode);
        _index.Replace(
            episode.Id,
            new IndexedState(1, "s", "eng"),
            [.. Enumerable.Range(0, 60).Select(i => new SubtitleCue(i, i, "hello " + i))]);

        using var all = JsonDocument.Parse(Json(_controller.GetQuotes("hello", 1000)));
        var items = all.RootElement.GetProperty("items");
        Assert.Equal(50, items.GetArrayLength());
        Assert.Equal("Episode", items[0].GetProperty("type").GetString());
        Assert.Equal("Show", items[0].GetProperty("seriesName").GetString());
        Assert.Equal(episode.SeriesId.ToString("N"), items[0].GetProperty("seriesId").GetString());
        Assert.Equal(1, items[0].GetProperty("seasonNumber").GetInt32());
        Assert.Equal(2, items[0].GetProperty("episodeNumber").GetInt32());

        using var one = JsonDocument.Parse(Json(_controller.GetQuotes("hello", -5)));
        Assert.Equal(1, one.RootElement.GetProperty("items").GetArrayLength());
    }

    [Theory]
    [InlineData(null)]
    [InlineData("   ")]
    [InlineData(" a ")]
    [InlineData("!?")]
    public void ShortQueriesFindNothing(string? query) =>
        Assert.Equal("""{"items":[]}""", Json(_controller.GetQuotes(query)));

    [Fact]
    public async Task RequiresAUser()
    {
        SignIn(Guid.Empty);
        Assert.IsType<ForbidResult>(_controller.GetQuotes("père"));
        Assert.IsType<ForbidResult>(await Post("pause", null));
        _users.DidNotReceive().GetUserById(Guid.Empty);

        // A user that is gone
        SignIn(Guid.NewGuid());
        Assert.Equal(403, Assert.IsType<StatusCodeResult>(_controller.GetQuotes("père")).StatusCode);
    }

    [Fact]
    public async Task SendsReactionsToTheLanternMembersOfTheGroup()
    {
        Assert.IsType<NoContentResult>(await Post("reaction", "😂"));
        var sent = Sent();
        Assert.Equal(["own", "tv"], sent.Select(message => message.Session).Order());
        Assert.All(sent, message => Assert.Equal(GeneralCommandType.SendString, message.Command.Name));

        var text = sent[0].Command.Arguments["String"];
        Assert.StartsWith("lantern:syncplay:{\"groupId\":\"" + _group.ToString("N") + "\",\"userId\":\"" + _user.Id.ToString("N") + "\"", text, StringComparison.Ordinal);
        using var json = JsonDocument.Parse(text["lantern:syncplay:".Length..]);
        Assert.Equal(_user.Username, json.RootElement.GetProperty("userName").GetString());
        Assert.Equal("reaction", json.RootElement.GetProperty("kind").GetString());
        Assert.Equal("😂", json.RootElement.GetProperty("emoji").GetString());
        Assert.Equal(68520000000, json.RootElement.GetProperty("positionTicks").GetInt64());
    }

    [Fact]
    public async Task OneUnreachableDeviceDoesNotFailTheRequest()
    {
        _sessions.SendGeneralCommand(Arg.Any<string>(), "own", Arg.Any<GeneralCommand>(), Arg.Any<CancellationToken>())
            .ThrowsAsync(new InvalidOperationException());
        Assert.IsType<NoContentResult>(await Post("seek", null));
        Assert.Contains(Sent(), message => message.Session == "tv");
    }

    [Theory]
    [InlineData("reaction", "👍")]
    [InlineData("reaction", null)]
    [InlineData("reaction", "")]
    [InlineData("stop", null)]
    [InlineData("Pause", null)]
    public async Task RejectsUnknownKindsAndEmojis(string kind, string? emoji)
    {
        Assert.IsType<BadRequestObjectResult>(await Post(kind, emoji));
        Assert.Empty(Sent());
    }

    [Theory]
    [InlineData("\U0001F602")]
    [InlineData("\U0001F62E")]
    [InlineData("\u2764\uFE0F")]
    [InlineData("\U0001F525")]
    public async Task AcceptsTheFourEmojis(string emoji) => Assert.IsType<NoContentResult>(await Post("reaction", emoji));

    [Fact]
    public async Task RejectsBadPositionsAndGroups()
    {
        Assert.IsType<BadRequestObjectResult>(await Post("pause", null, position: null));
        Assert.IsType<BadRequestObjectResult>(await Post("pause", null, position: -1));
        Assert.IsType<BadRequestObjectResult>(await Post("pause", null, group: "x"));
        Assert.Equal(403, Assert.IsType<StatusCodeResult>(await Post("pause", null, group: Guid.NewGuid().ToString())).StatusCode);
        Assert.Empty(Sent());
    }

    [Fact]
    public async Task OnlyMembersMaySendEvents()
    {
        _syncPlay.GetGroup(Arg.Any<SessionInfo>(), _group).Returns(
            new GroupInfoDto(_group, "Soirée", GroupStateType.Playing, ["Ana"], DateTime.UtcNow));
        Assert.Equal(403, Assert.IsType<StatusCodeResult>(await Post("pause", null)).StatusCode);
        Assert.Empty(Sent());
    }

    [Fact]
    public void LimitsSimultaneousSearchesPerUserAndInTotal()
    {
        var own = Enumerable.Range(0, RequestLimiter.MaxSearchesPerUser).Select(_ => _limiter.TryStartSearch(_user.Id)!).ToList();
        Assert.Equal(429, Assert.IsType<StatusCodeResult>(_controller.GetQuotes("père")).StatusCode);

        own[0].Dispose();
        own[0].Dispose(); // frees one place only
        Assert.IsType<JsonResult>(_controller.GetQuotes("père"));
        Assert.NotNull(_limiter.TryStartSearch(_user.Id)); // the request gave its place back
        Assert.Null(_limiter.TryStartSearch(_user.Id));

        var others = Enumerable.Range(0, RequestLimiter.MaxSearches - RequestLimiter.MaxSearchesPerUser)
            .Select(_ => _limiter.TryStartSearch(Guid.NewGuid())).ToList();
        Assert.All(others, Assert.NotNull);
        Assert.Null(_limiter.TryStartSearch(Guid.NewGuid()));
    }

    [Fact]
    public async Task LimitsTheSyncPlayEventsOfAUser()
    {
        for (var i = 0; i < RequestLimiter.MaxEventsPerSecond; i++)
        {
            Assert.IsType<NoContentResult>(await Post("pause", null));
        }

        Assert.Equal(429, Assert.IsType<StatusCodeResult>(await Post("pause", null)).StatusCode);
        Assert.True(_limiter.TryAcceptEvent(Guid.NewGuid()));

        _time.Now += TimeSpan.FromSeconds(1).Ticks;
        Assert.IsType<NoContentResult>(await Post("pause", null));
    }

    private sealed class FakeTime : TimeProvider
    {
        public long Now { get; set; }

        public override long TimestampFrequency => TimeSpan.TicksPerSecond;

        public override long GetTimestamp() => Now;
    }
}
