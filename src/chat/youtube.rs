//! YouTube live chat, through the official Data API v3 with the key of the user.
//!
//! `videos.list` finds the chat of a stream (1 unit), then `liveChatMessages.list` reads it (5
//! units each time). Google gives 10,000 units a day: one request every ten seconds lasts five
//! hours and a half.

use super::{Line, MAX_NAME, MAX_TEXT, Message, own_color};
use crate::json::{Json, parse_json};
use crate::net::encode;
use crate::scripts::clean;
use std::time::Duration;

const API: &str = "https://youtube.googleapis.com/youtube/v3";
/// Even when YouTube allows more: see the quota above.
pub const BEAT: Duration = Duration::from_secs(10);
pub const MAX_WAIT: Duration = Duration::from_secs(120);

/// The stream in the address that the user typed.
pub fn video_id(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let address = typed.split_once("://").map_or(typed, |(_, rest)| rest);
    let (host, path) = address.split_once('/')?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = path.split('/');
    let id = match host.to_ascii_lowercase().as_str() {
        "youtu.be" => parts.next(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "studio.youtube.com" => {
            match parts.next() {
                Some("live" | "video") => parts.next(),
                Some("watch" | "live_chat") => query.split('&').find_map(|q| q.strip_prefix("v=")),
                _ => None,
            }
        }
        _ => None,
    }?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (id.len() == 11 && id.bytes().all(plain)).then(|| id.into())
}

/// The key goes in a header, never in an address: nothing else may pass.
pub fn header(key: &str) -> Option<String> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    let good = !key.is_empty() && key.len() <= 200 && key.bytes().all(plain);
    good.then(|| format!("X-Goog-Api-Key: {key}"))
}

pub fn video_url(id: &str) -> String {
    let id = encode(id);
    format!(
        "{API}/videos?part=liveStreamingDetails&id={id}&fields=items/liveStreamingDetails/activeLiveChatId"
    )
}

pub fn messages_url(chat: &str, token: Option<&str>) -> String {
    let token = token.map_or(String::new(), |t| format!("&pageToken={}", encode(t)));
    let fields = "nextPageToken,pollingIntervalMillis,offlineAt,items(id,\
        snippet(type,displayMessage,userBannedDetails/bannedUserDetails/channelId),\
        authorDetails(channelId,displayName))";
    format!(
        "{API}/liveChat/messages?part=id,snippet,authorDetails&maxResults=200&liveChatId={}&fields={fields}{token}",
        encode(chat)
    )
}

/// Why the chat cannot be read. The words of the server are never shown nor logged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    /// The only one that is tried again.
    Offline,
    NoKey,
    BadKey,
    Quota,
    /// The API is not enabled for this key, or the key is limited to something else.
    Refused,
    NotLive,
    Ended,
}

impl Problem {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Problem::Offline, true) => "Pas de connexion. Nouvel essai bientôt.",
            (Problem::Offline, false) => "No connection. Trying again soon.",
            (Problem::NoKey, true) => {
                "Il manque la clé YouTube. Ajoute-la dans Réglages, page Streaming."
            }
            (Problem::NoKey, false) => {
                "The YouTube key is missing. Add it in Settings, Streaming page."
            }
            (Problem::BadKey, true) => {
                "YouTube ne reconnaît pas ta clé. Vérifie-la dans Réglages, page Streaming."
            }
            (Problem::BadKey, false) => {
                "YouTube does not know your key. Check it in Settings, Streaming page."
            }
            (Problem::Quota, true) => {
                "Ta clé a atteint sa limite du jour. Elle repart à zéro à minuit, heure de Californie."
            }
            (Problem::Quota, false) => {
                "Your key reached its limit for today. It starts again at midnight, California time."
            }
            (Problem::Refused, true) => {
                "YouTube refuse la demande. Vérifie que « YouTube Data API v3 » est activée pour ta clé."
            }
            (Problem::Refused, false) => {
                "YouTube refuses. Check that \"YouTube Data API v3\" is enabled for your key."
            }
            (Problem::NotLive, true) => "Pas de chat public en direct à cette adresse.",
            (Problem::NotLive, false) => "No public live chat at this address.",
            (Problem::Ended, true) => "Le direct est terminé, ou son chat est fermé.",
            (Problem::Ended, false) => "The stream is over, or its chat is closed.",
        }
    }

    /// From an answer that is not a success.
    pub fn read(status: u32, body: &[u8]) -> Problem {
        let json = parse_json(body).unwrap_or(Json::Null);
        let error = json.get("error").unwrap_or(&Json::Null);
        let given = |reason: &str| {
            let mut all = error.list("errors").iter().chain(error.list("details"));
            all.any(|e| e.str("reason") == Some(reason))
        };
        if given("quotaExceeded") || given("dailyLimitExceeded") {
            Problem::Quota
        } else if given("API_KEY_INVALID") || given("keyInvalid") || status == 401 {
            Problem::BadKey
        } else if given("liveChatEnded") || given("liveChatDisabled") || status == 404 {
            Problem::Ended
        } else if status == 429 || status >= 500 || given("rateLimitExceeded") {
            Problem::Offline
        } else {
            Problem::Refused
        }
    }
}

/// The chat of the stream, `None` when it is not live.
pub fn chat_id(json: &Json) -> Option<&str> {
    let video = json.list("items").first()?;
    video.get("liveStreamingDetails")?.str("activeLiveChatId")
}

#[derive(Debug)]
pub struct Page {
    pub lines: Vec<Line>,
    pub next: Option<String>,
    pub wait: Duration,
    pub ended: bool,
}

pub fn read_page(json: &Json) -> Page {
    let asked = json.number("pollingIntervalMillis").unwrap_or(0.0);
    let kind =
        |item: &Json| item.get("snippet").and_then(|s| s.str("type")) == Some("chatEndedEvent");
    let items = json.list("items");
    Page {
        lines: items.iter().map(read_item).collect(),
        next: json.str("nextPageToken").map(Into::into),
        // The conversion turns anything odd into a number in range.
        wait: Duration::from_millis(asked as u64).clamp(BEAT, MAX_WAIT),
        ended: json.str("offlineAt").is_some() || items.iter().any(kind),
    }
}

fn read_item(item: &Json) -> Line {
    let nothing = Json::Null;
    let snippet = item.get("snippet").unwrap_or(&nothing);
    let author = item.get("authorDetails").unwrap_or(&nothing);
    let id = item.str("id").unwrap_or_default();
    match snippet.str("type") {
        Some("tombstone") => return Line::Delete(id.into()),
        Some("userBannedEvent") => {
            let banned = snippet.get("userBannedDetails");
            let banned = banned.and_then(|b| b.get("bannedUserDetails")?.str("channelId"));
            return banned.map_or(Line::Other, |login| Line::ClearUser(login.into()));
        }
        _ => {}
    }
    // Paid messages and new members have one too.
    let text = clean(snippet.str("displayMessage").unwrap_or_default(), MAX_TEXT);
    let login = author.str("channelId").unwrap_or_default();
    if text.is_empty() || login.is_empty() {
        return Line::Other;
    }
    Line::Message(Message {
        id: id.into(),
        login: login.into(),
        name: clean(author.str("displayName").unwrap_or_default(), MAX_NAME),
        color: own_color(login),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> Json {
        parse_json(text.as_bytes()).unwrap()
    }

    #[test]
    fn addresses() {
        for typed in [
            "https://www.youtube.com/watch?v=aB3-_xyz012&t=5s",
            "youtube.com/live/aB3-_xyz012?feature=share",
            " https://youtu.be/aB3-_xyz012 ",
            "https://studio.youtube.com/video/aB3-_xyz012/livestreaming",
            "https://www.youtube.com/live_chat?is_popout=1&v=aB3-_xyz012",
        ] {
            assert_eq!(video_id(typed).as_deref(), Some("aB3-_xyz012"), "{typed}");
        }
        for wrong in [
            "",
            "aB3-_xyz012",
            "twitch.tv/foo",
            "youtube.com/@foo",
            "youtube.com.evil.example/live/aB3-_xyz012",
            "youtu.be/aB3-_xyz01\r",
            "youtu.be/é",
        ] {
            assert_eq!(video_id(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_key_stays_in_its_header() {
        assert_eq!(header("Ab-1_.").as_deref(), Some("X-Goog-Api-Key: Ab-1_."));
        for wrong in ["", "a b", "a\r\nHost: x", "é", &"a".repeat(201)] {
            assert_eq!(header(wrong), None);
        }
        let url = messages_url("a&b", Some("c=d"));
        assert!(url.contains("liveChatId=a%26b&") && url.ends_with("&pageToken=c%3Dd"));
    }

    #[test]
    fn problems() {
        let error = |status, body: &str| Problem::read(status, body.as_bytes());
        let reason = |r| format!(r#"{{"error":{{"errors":[{{"reason":"{r}"}}]}}}}"#);
        let bad = r#"{"error":{"errors":[{"reason":"badRequest"}],"details":[{"reason":"API_KEY_INVALID"}]}}"#;
        assert_eq!(error(400, bad), Problem::BadKey);
        assert_eq!(error(403, &reason("quotaExceeded")), Problem::Quota);
        assert_eq!(error(403, &reason("rateLimitExceeded")), Problem::Offline);
        assert_eq!(error(403, &reason("liveChatEnded")), Problem::Ended);
        assert_eq!(error(403, &reason("accessNotConfigured")), Problem::Refused);
        assert_eq!(error(503, "<html>"), Problem::Offline);
        assert_eq!(error(403, "[]"), Problem::Refused);
    }

    #[test]
    fn pages() {
        let page = read_page(&json(
            r#"{"nextPageToken":"n","pollingIntervalMillis":20000,"items":[
            {"id":"1","snippet":{"type":"textMessageEvent","displayMessage":"hi\u202e"},"authorDetails":{"channelId":"UC1","displayName":"Zoé"}},
            {"id":"0","snippet":{"type":"tombstone"}},
            {"id":"2","snippet":{"type":"userBannedEvent","userBannedDetails":{"bannedUserDetails":{"channelId":"UC1"}}}},
            {"id":"3","snippet":{"type":"pollEvent"},"authorDetails":{"channelId":"UC2"}},
            7]}"#,
        ));
        let Line::Message(m) = &page.lines[0] else {
            panic!("{page:?}");
        };
        assert_eq!((&m.name[..], &m.text[..]), ("Zoé", "hi"));
        assert_eq!(page.lines[1], Line::Delete("0".into()));
        assert_eq!(page.lines[2], Line::ClearUser("UC1".into()));
        assert_eq!(page.lines[3..], [Line::Other, Line::Other]);
        assert_eq!(page.wait, Duration::from_secs(20));
        assert!(!page.ended && page.next.as_deref() == Some("n"));

        // Never faster than the quota allows, nor asleep for good.
        assert_eq!(read_page(&Json::Null).wait, BEAT);
        for odd in ["1", "-5", "1e300"] {
            let page = read_page(&json(&format!(r#"{{"pollingIntervalMillis":{odd}}}"#)));
            assert!((BEAT..=MAX_WAIT).contains(&page.wait));
        }
        let over = r#"{"items":[{"snippet":{"type":"chatEndedEvent"}}]}"#;
        assert!(read_page(&json(over)).ended);
        assert!(read_page(&json(r#"{"offlineAt":"2026-01-01T00:00:00Z"}"#)).ended);
    }

    #[test]
    fn the_chat_of_a_stream() {
        let live = r#"{"items":[{"liveStreamingDetails":{"activeLiveChatId":"c"}}]}"#;
        assert_eq!(chat_id(&json(live)), Some("c"));
        for none in [
            "{}",
            r#"{"items":[]}"#,
            r#"{"items":[{"liveStreamingDetails":{}}]}"#,
        ] {
            assert_eq!(chat_id(&json(none)), None);
        }
    }
}
