using System.Security.Claims;
using System.Text.Json;
using Lantern.Server.Quotes;
using Lantern.Server.SyncPlay;
using MediaBrowser.Controller.Entities;
using MediaBrowser.Controller.Entities.TV;
using MediaBrowser.Controller.Library;
using MediaBrowser.Controller.Session;
using MediaBrowser.Controller.SyncPlay;
using MediaBrowser.Model.Session;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Logging;

namespace Lantern.Server.Api;

[ApiController]
[Authorize]
[Route("Lantern")]
public sealed class LanternController(
    QuoteIndex index,
    ILibraryManager libraryManager,
    IUserManager userManager,
    ISessionManager sessionManager,
    ISyncPlayManager syncPlayManager,
    RequestLimiter limiter,
    ILogger<LanternController> logger) : ControllerBase
{
    private const string ClientName = "Lantern";

    // Set explicitly: the server answers in PascalCase and leaves out null values by default
    private static readonly JsonSerializerOptions _json = new(JsonSerializerDefaults.Web);

    [HttpGet("Capabilities")]
    public ActionResult GetCapabilities()
    {
        var (items, lines) = index.Count();
        return new JsonResult(new CapabilitiesResponse(Plugin.ApiVersion, true, true, items, lines), _json);
    }

    [HttpGet("Quotes")]
    public ActionResult GetQuotes([FromQuery] string? query, [FromQuery] int limit = 20)
    {
        var userId = UserId();
        if (userId == Guid.Empty)
        {
            // API key: no user whose access rights could be applied
            return Forbid();
        }

        var user = userManager.GetUserById(userId);
        if (user is null)
        {
            return StatusCode(StatusCodes.Status403Forbidden);
        }

        query = query?.Trim() ?? string.Empty;
        if (query.Length < 2)
        {
            return new JsonResult(new QuotesResponse([]), _json);
        }

        using var search = limiter.TryStartSearch(userId);
        if (search is null)
        {
            return StatusCode(StatusCodes.Status429TooManyRequests);
        }

        var items = new Dictionary<Guid, BaseItem>();
        bool IsVisible(Guid id)
        {
            // "Standalone" also checks the access to the library; IsVisible alone only checks the ratings and tags
            if (libraryManager.GetItemById(id) is not { } item || !item.IsVisibleStandalone(user))
            {
                return false;
            }

            items[id] = item;
            return true;
        }

        var hits = index.Search(query, Math.Clamp(limit, 1, 50), IsVisible, HttpContext.RequestAborted);
        return new JsonResult(new QuotesResponse([.. hits.Select(hit => ToResult(hit, items[hit.ItemId]))]), _json);
    }

    [HttpPost("SyncPlay/Event")]
    public async Task<ActionResult> PostSyncPlayEvent([FromBody] SyncPlayEventRequest request)
    {
        if (request.Validate() is { } error)
        {
            return BadRequest(error);
        }

        var userId = UserId();
        if (userId == Guid.Empty)
        {
            return Forbid();
        }

        if (!limiter.TryAcceptEvent(userId))
        {
            return StatusCode(StatusCodes.Status429TooManyRequests);
        }

        var user = userManager.GetUserById(userId);
        var deviceId = User.FindFirstValue("Jellyfin-DeviceId");
        var session = sessionManager.Sessions
            .Where(candidate => candidate.UserId == userId)
            .OrderByDescending(candidate => candidate.DeviceId == deviceId)
            .FirstOrDefault();
        if (user is null || session is null)
        {
            return StatusCode(StatusCodes.Status403Forbidden);
        }

        // The server also returns the groups that the user could join
        var groupId = Guid.Parse(request.GroupId!);
        var members = syncPlayManager.GetGroup(session, groupId)?.Participants;
        if (members is null || !members.Contains(user.Username))
        {
            return StatusCode(StatusCodes.Status403Forbidden);
        }

        var message = new SyncPlayEventMessage(
            groupId.ToString("N"),
            userId.ToString("N"),
            user.Username,
            request.Kind!,
            request.Kind == "reaction" ? request.Emoji : null,
            request.PositionTicks!.Value);
        var text = message.ToCommandText();

        // Only Lantern understands these messages, and only the members are concerned
        var targets = sessionManager.Sessions
            .Where(target => target.Client?.Contains(ClientName, StringComparison.OrdinalIgnoreCase) == true
                && members.Contains(target.UserName))
            .ToList();
        await Task.WhenAll(targets.Select(target => SendAsync(target.Id, userId, text))).ConfigureAwait(false);
        return NoContent();
    }

    private async Task SendAsync(string sessionId, Guid userId, string text)
    {
        var command = new GeneralCommand { Name = GeneralCommandType.SendString, ControllingUserId = userId };
        command.Arguments["String"] = text;
        try
        {
            // No controlling session: members may not have the right to control each other's devices.
            // Their membership was checked above. Not tied to the request: everyone gets the message.
            await sessionManager.SendGeneralCommand(string.Empty, sessionId, command, CancellationToken.None).ConfigureAwait(false);
        }
        catch (Exception e)
        {
            // This device has just left: the others still get the message
            logger.LogDebug(e, "SyncPlay event not delivered to session {Session}", sessionId);
        }
    }

    private Guid UserId() => Guid.TryParse(User.FindFirstValue("Jellyfin-UserId"), out var id) ? id : Guid.Empty;

    private static QuoteResult ToResult(QuoteHit hit, BaseItem item)
    {
        var episode = item as Episode;
        return new QuoteResult(
            item.Id.ToString("N"),
            item.Name,
            episode is null ? "Movie" : "Episode",
            episode?.SeriesName,
            episode is null || episode.SeriesId == Guid.Empty ? null : episode.SeriesId.ToString("N"),
            episode?.ParentIndexNumber,
            episode?.IndexNumber,
            item.ProductionYear,
            hit.StartTicks,
            hit.EndTicks,
            hit.Text,
            hit.Language);
    }
}
