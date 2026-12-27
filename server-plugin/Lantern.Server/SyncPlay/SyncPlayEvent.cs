using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Lantern.Server.SyncPlay;

/// <summary>Body of <c>POST /Lantern/SyncPlay/Event</c>.</summary>
public sealed class SyncPlayEventRequest
{
    [JsonPropertyName("groupId")]
    public string? GroupId { get; set; }

    [JsonPropertyName("kind")]
    public string? Kind { get; set; }

    [JsonPropertyName("emoji")]
    public string? Emoji { get; set; }

    [JsonPropertyName("positionTicks")]
    public long? PositionTicks { get; set; }

    /// <summary>What is wrong with the request, or null.</summary>
    public string? Validate()
    {
        if (!Guid.TryParse(GroupId, out _))
        {
            return "groupId is not valid";
        }

        if (Kind is not ("reaction" or "pause" or "unpause" or "seek"))
        {
            return "kind must be reaction, pause, unpause or seek";
        }

        if (Kind == "reaction" && Emoji is not ("😂" or "😮" or "❤️" or "🔥"))
        {
            return "emoji must be 😂, 😮, ❤️ or 🔥";
        }

        return PositionTicks is null or < 0 ? "positionTicks is missing or negative" : null;
    }
}

/// <summary>What the members of the group receive, as the text of a "SendString" command.</summary>
public sealed record SyncPlayEventMessage(
    [property: JsonPropertyName("groupId")] string GroupId,
    [property: JsonPropertyName("userId")] string UserId,
    [property: JsonPropertyName("userName")] string UserName,
    [property: JsonPropertyName("kind")] string Kind,
    [property: JsonPropertyName("emoji")] string? Emoji,
    [property: JsonPropertyName("positionTicks")] long PositionTicks)
{
    public const string Prefix = "lantern:syncplay:";

    // Leaves accents as they are; the text is never inserted into a page
    private static readonly JsonSerializerOptions _json = new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    public string ToCommandText() => Prefix + JsonSerializer.Serialize(this, _json);
}
