//! Public counts and prices, asked to services whose terms allow it:
//! - GitHub, public events and profile. 60 requests per hour without a token, 30 days and 300
//!   events at most (https://docs.github.com/en/rest/activity/events).
//! - Bluesky, profile from its public host. Mastodon, search for an account without a token
//!   (https://docs.joinmastodon.org/methods/search/).
//! - Alpha Vantage for stocks, with the free key of the user: personal and non commercial use, 25
//!   requests per day, prices of the end of the day (https://www.alphavantage.co/documentation/).
//! - CoinGecko for crypto, through its public address without a key: about 5 requests a minute, and
//!   its name next to the prices (https://docs.coingecko.com/docs/keyless-public-api).
//!
//! YouTube, Twitch, X, Instagram and TikTok give their counts only to an app with a key.

use super::time::{DAY, day_number};
use crate::json::Json;
use crate::net::encode;

/// Days in the grid, today included.
pub const DAYS: usize = 30;
/// Events in a page of GitHub, and the most pages it has.
pub const PAGE: usize = 100;
pub const PAGES: usize = 3;
/// Two widgets with this many stay under 25 requests per day, asked every 8 hours.
const MAX_STOCKS: usize = 4;

/// What comes after `https://www.`, without the slash at the end.
fn bare(text: &str) -> &str {
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |t| t.1);
    text.strip_prefix("www.")
        .unwrap_or(text)
        .trim_end_matches('/')
}

fn after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.get(..prefix.len())?;
    let rest = &text[prefix.len()..];
    start.eq_ignore_ascii_case(prefix).then(|| rest.trim())
}

fn word(text: &str, max: usize, others: &str) -> Option<String> {
    let known = |c: char| c.is_ascii_alphanumeric() || others.contains(c);
    let valid = !text.is_empty() && text.len() <= max && text.chars().all(known);
    valid.then(|| text.to_string())
}

/// "name", "@name" or "github.com/name".
pub fn github_user(text: &str) -> Option<String> {
    let text = bare(text);
    let name = after(text, "github.com/")
        .or(after(text, "github:"))
        .unwrap_or(text);
    word(name.strip_prefix('@').unwrap_or(name), 39, "-_")
}

pub fn events_url(user: &str, page: usize) -> String {
    let user = encode(user);
    format!("https://api.github.com/users/{user}/events/public?per_page={PAGE}&page={page}")
}

/// Seconds from 1970 of "2026-12-28T09:30:00Z".
fn instant(text: &str) -> Option<f64> {
    let part = |from: usize, to: usize| -> Option<i64> {
        let digits = text.get(from..to)?;
        let valid = digits.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| digits.parse().ok())?
    };
    let (month, day) = (part(5, 7)?, part(8, 10)?);
    let valid = (1..=12).contains(&month) && (1..=31).contains(&day);
    let seconds = part(11, 13)? * 3600 + part(14, 16)? * 60 + part(17, 19)?;
    valid.then(|| day_number(part(0, 4).unwrap_or(0), month, day) as f64 * DAY + seconds as f64)
}

/// When each contribution of a page was made, and whether the page was full.
pub fn read_events(json: &Json) -> Option<(Vec<f64>, bool)> {
    let Json::Array(events) = json else {
        return None;
    };
    // Stars, copies and access say nothing of the work done.
    let others = [
        "WatchEvent",
        "ForkEvent",
        "MemberEvent",
        "PublicEvent",
        "DeleteEvent",
    ];
    let made = |e: &&Json| e.str("type").is_some_and(|t| !others.contains(&t));
    let times = events.iter().take(PAGE).filter(made);
    let times = times.filter_map(|e| instant(e.str("created_at")?));
    Some((times.collect(), events.len() >= PAGE))
}

/// How many on each of the last days, today at the end. `offset` is the one of the local time.
pub fn by_day(times: &[f64], today: i64, offset: f64) -> Vec<u32> {
    let mut days = vec![0; DAYS];
    for time in times {
        let day = ((time + offset) / DAY).floor() - (today - DAYS as i64 + 1) as f64;
        if (0.0..DAYS as f64).contains(&day) {
            days[day as usize] += 1;
        }
    }
    days
}

#[derive(Clone, Debug, PartialEq)]
pub enum Account {
    GitHub(String),
    Bluesky(String),
    Mastodon { user: String, host: String },
}

/// The link of a profile, "@name@server" for Mastodon, "name.bsky.social" for Bluesky, or a name
/// alone for GitHub.
// shortcut: a Mastodon server whose addresses use another domain is not found, follow its WebFinger
// if users have one
pub fn account(text: &str) -> Option<Account> {
    let text = bare(text);
    if after(text, "github.com/")
        .or(after(text, "github:"))
        .is_some()
    {
        return github_user(text).map(Account::GitHub);
    }
    let handle = |name: &str| {
        let name = name.strip_prefix('@').unwrap_or(name);
        let name = word(name, 253, "-.").filter(|n| n.contains('.'))?;
        Some(Account::Bluesky(name))
    };
    if let Some(name) = after(text, "bsky.app/profile/").or(after(text, "bluesky:")) {
        return handle(name);
    }
    let text = after(text, "mastodon:").unwrap_or(text);
    let parts = match text.split_once("/@") {
        Some((host, user)) => Some((user, host)),
        None => text.strip_prefix('@').unwrap_or(text).split_once('@'),
    };
    if let Some((user, host)) = parts {
        let host = word(host, 253, "-.").filter(|h| h.contains('.'))?;
        let user = word(user, 100, "-_.")?;
        return Some(Account::Mastodon { user, host });
    }
    if text.contains('.') {
        handle(text)
    } else {
        github_user(text).map(Account::GitHub)
    }
}

impl Account {
    pub fn name(&self) -> &str {
        match self {
            Account::GitHub(name) | Account::Bluesky(name) => name,
            Account::Mastodon { user, .. } => user,
        }
    }

    /// The service, and its page.
    pub fn source(&self) -> (&'static str, &'static str) {
        match self {
            Account::GitHub(_) => ("GitHub", "https://github.com/"),
            Account::Bluesky(_) => ("Bluesky", "https://bsky.app/"),
            Account::Mastodon { .. } => ("Mastodon", "https://joinmastodon.org/"),
        }
    }

    pub fn url(&self) -> String {
        match self {
            Account::GitHub(name) => format!("https://api.github.com/users/{}", encode(name)),
            Account::Bluesky(name) => format!(
                "https://public.api.bsky.app/xrpc/app.bsky.actor.getProfile?actor={}",
                encode(name)
            ),
            Account::Mastodon { user, host } => format!(
                "https://{host}/api/v2/search?type=accounts&limit=5&q={}",
                encode(&format!("@{user}@{host}"))
            ),
        }
    }

    pub fn read(&self, json: &Json) -> Option<u64> {
        let count = match self {
            Account::GitHub(_) => json.number("followers"),
            Account::Bluesky(_) => json.number("followersCount"),
            Account::Mastodon { user, host } => {
                // The server leaves its own name out, and may add accounts that look alike.
                let whole = format!("{user}@{host}");
                let mine = |a: &&Json| {
                    a.str("acct").is_some_and(|name| {
                        name.eq_ignore_ascii_case(user) || name.eq_ignore_ascii_case(&whole)
                    })
                };
                let found = json.list("accounts").iter().find(mine);
                found.and_then(|a| a.number("followers_count"))
            }
        }?;
        (0.0..1e12).contains(&count).then_some(count as u64)
    }
}

/// "12 345", or "12,345" in English.
pub fn thousands(number: u64, fr: bool) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if fr { '\u{a0}' } else { ',' });
        }
        out.push(c);
    }
    out
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || ",;".contains(c))
        .filter(|w| !w.is_empty())
}

/// A key looks like nothing else here: longer than any symbol, only letters and digits.
fn is_key(word: &str) -> bool {
    (14..=40).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Takes the key out of what was typed, for it is not to be shown nor kept with the rest.
pub fn take_key(text: &str) -> (Option<String>, String) {
    let key = words(text).find(|w| is_key(w)).map(String::from);
    let rest: Vec<&str> = words(text).filter(|w| !is_key(w)).collect();
    (key, rest.join(", "))
}

/// "AAPL, MBG.DEX": the symbols of Alpha Vantage.
pub fn stocks(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for symbol in words(text).filter_map(|w| word(w, 16, ".-")) {
        let symbol = symbol.to_uppercase();
        if !is_key(&symbol) && !all.contains(&symbol) && all.len() < MAX_STOCKS {
            all.push(symbol);
        }
    }
    all
}

pub fn quote_url(symbol: &str, key: &str) -> String {
    format!(
        "https://www.alphavantage.co/query?function=GLOBAL_QUOTE&symbol={}&apikey={}",
        encode(symbol),
        encode(key)
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub price: f64,
    /// Since the day before, in percents.
    pub change: f64,
    pub day: String,
}

#[derive(Debug, PartialEq)]
pub enum Reading {
    Quote(Quote),
    Unknown,
    /// Too many requests: the server says it in words, with a status of success.
    Limit,
}

pub fn read_quote(json: &Json) -> Reading {
    if json.str("Error Message").is_some() {
        return Reading::Unknown;
    }
    let Some(quote) = json.get("Global Quote") else {
        return Reading::Limit;
    };
    let number = |key| {
        let text = quote.str(key)?.trim_end_matches('%');
        text.parse::<f64>().ok().filter(|n| n.abs() < 1e12)
    };
    let read = || {
        Some(Quote {
            price: number("05. price")?,
            change: number("10. change percent")?,
            day: quote
                .str("07. latest trading day")?
                .chars()
                .take(10)
                .collect(),
        })
    };
    read().map_or(Reading::Unknown, Reading::Quote)
}

/// "+1,2 %"
pub fn change(percent: f64, fr: bool) -> String {
    // The server did not say.
    if percent.is_nan() {
        return "?".into();
    }
    // Without the sign of a zero.
    let text = format!("{:+.1} %", (percent * 10.0).round() / 10.0 + 0.0);
    if fr { text.replace('.', ",") } else { text }
}

/// "182,30"
pub fn price(value: f64, fr: bool) -> String {
    let text = format!("{value:.*}", if value.abs() < 1.0 { 4 } else { 2 });
    if fr { text.replace('.', ",") } else { text }
}

/// The coins most people have, by the letters they are known by.
const COINS: [(&str, &str); 16] = [
    ("BTC", "bitcoin"),
    ("ETH", "ethereum"),
    ("SOL", "solana"),
    ("XRP", "ripple"),
    ("BNB", "binancecoin"),
    ("ADA", "cardano"),
    ("DOGE", "dogecoin"),
    ("TRX", "tron"),
    ("AVAX", "avalanche-2"),
    ("DOT", "polkadot"),
    ("LINK", "chainlink"),
    ("LTC", "litecoin"),
    ("XMR", "monero"),
    ("XLM", "stellar"),
    ("USDT", "tether"),
    ("USDC", "usd-coin"),
];
const MONEY: [&str; 6] = ["EUR", "USD", "GBP", "CHF", "CAD", "JPY"];

/// "BTC eth solana USD": up to three coins, as they are shown and as the server names them, then
/// the currency. Another coin is typed by its name on the server.
pub fn coins(text: &str, fr: bool) -> Option<(Vec<(String, String)>, &'static str)> {
    let mut all: Vec<(String, String)> = Vec::new();
    let mut money = if fr { "EUR" } else { "USD" };
    for text in words(text) {
        let upper = text.to_ascii_uppercase();
        if let Some(known) = MONEY.iter().find(|m| **m == upper) {
            money = known;
            continue;
        }
        let known = COINS
            .iter()
            .find(|c| c.0 == upper || c.1.eq_ignore_ascii_case(text));
        let coin = match known {
            Some((letters, id)) => (letters.to_string(), id.to_string()),
            None => (text.to_string(), word(&text.to_ascii_lowercase(), 60, "-")?),
        };
        if all.len() < 3 && !all.contains(&coin) {
            all.push(coin);
        }
    }
    (!all.is_empty()).then_some((all, money))
}

/// The names come from `coins`: letters, digits and dashes.
pub fn coins_url(coins: &[(String, String)], money: &str) -> String {
    let ids: Vec<&str> = coins.iter().map(|c| &*c.1).collect();
    format!(
        "https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies={}\
         &include_24hr_change=true",
        ids.join(","),
        money.to_ascii_lowercase()
    )
}

/// `None` for a coin that the server does not know.
pub fn read_coins(
    json: &Json,
    coins: &[(String, String)],
    money: &str,
) -> Vec<(String, Option<Quote>)> {
    let key = money.to_ascii_lowercase();
    let read = |id: &str| {
        let coin = json.get(id)?;
        let price = coin.number(&key)?;
        (price.is_finite() && price >= 0.0).then(|| Quote {
            price,
            change: coin
                .number(&format!("{key}_24h_change"))
                .unwrap_or(f64::NAN),
            day: format!("24 h · {money}"),
        })
    };
    coins
        .iter()
        .map(|(name, id)| (name.clone(), read(id)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;

    #[test]
    fn coins_and_their_prices() {
        let (all, money) = coins("btc, Ethereum pepe sol usd", true).unwrap();
        let names: Vec<&str> = all.iter().map(|c| &*c.0).collect();
        assert_eq!((&names[..], money), (&["BTC", "ETH", "pepe"][..], "USD"));
        assert_eq!(coins("BTC", true).unwrap().1, "EUR");
        assert_eq!(coins("EUR", true), None);
        assert_eq!(coins("a&b=c", true), None);
        assert!(coins_url(&all, money).contains("?ids=bitcoin,ethereum,pepe&vs_currencies=usd&"));
        let reply = json(r#"{"bitcoin":{"usd":76975,"usd_24h_change":-1.409},"ethereum":{}}"#);
        let read = read_coins(&reply, &all, money);
        let quote = read[0].1.as_ref().unwrap();
        assert_eq!((quote.price, quote.change), (76975.0, -1.409));
        assert!(read[1].1.is_none() && read[2].1.is_none());
    }

    fn json(text: &str) -> Json {
        parse_json(text.as_bytes()).unwrap()
    }

    #[test]
    fn contributions_fall_on_their_day() {
        let page = json(
            r#"[{"type":"PushEvent","created_at":"2026-12-28T23:30:00Z"},
            {"type":"WatchEvent","created_at":"2026-12-28T10:00:00Z"},
            {"type":"IssuesEvent","created_at":"2026-12-27T10:00:00Z"},
            {"type":"PushEvent","created_at":"2026-13-27T10:00:00Z"},
            {"type":"PushEvent","created_at":"é026-11"},{"type":"PushEvent"},3]"#,
        );
        let (times, full) = read_events(&page).unwrap();
        assert_eq!((times.len(), full), (2, false));
        let today = day_number(2026, 12, 29);
        // One hour ahead, the first one is made after midnight.
        let days = by_day(&times, today, 3600.0);
        assert_eq!((days.len(), &days[27..]), (DAYS, &[1, 0, 1][..]));
        assert_eq!(by_day(&times, today + 40, 0.0).iter().sum::<u32>(), 0);
        assert_eq!(by_day(&times, today - 40, 0.0).iter().sum::<u32>(), 0);
        assert_eq!(by_day(&[f64::NAN, 1e300, -1e300], today, 0.0).len(), DAYS);
        assert_eq!(read_events(&json("{}")), None);
    }

    #[test]
    fn accounts() {
        let github = |n: &str| Some(Account::GitHub(n.into()));
        let bluesky = |n: &str| Some(Account::Bluesky(n.into()));
        let mastodon = Some(Account::Mastodon {
            user: "someone".into(),
            host: "example.social".into(),
        });
        for (text, expected) in [
            ("some-one", github("some-one")),
            (" https://github.com/some-one/ ", github("some-one")),
            ("GitHub:some-one", github("some-one")),
            ("someone.bsky.social", bluesky("someone.bsky.social")),
            ("@example.com", bluesky("example.com")),
            (
                "https://bsky.app/profile/example.com",
                bluesky("example.com"),
            ),
            ("@someone@example.social", mastodon.clone()),
            ("someone@example.social", mastodon.clone()),
            ("https://example.social/@someone", mastodon),
            ("", None),
            ("a b", None),
            ("some/one", None),
            ("@someone@example.social/x?y", None),
            ("@someone@localhost", None),
            ("é", None),
        ] {
            assert_eq!(account(text), expected, "{text}");
        }
    }

    #[test]
    fn followers() {
        let read = |who: &str, reply| account(who).unwrap().read(&json(reply));
        assert_eq!(read("a", r#"{"followers":12}"#), Some(12));
        assert_eq!(read("a.b", r#"{"followersCount":3.0}"#), Some(3));
        assert_eq!(read("a", r#"{"followers":-1}"#), None);
        let found = r#"{"accounts":[{"acct":"a@else.where","followers_count":1},
            {"acct":"A","followers_count":7}]}"#;
        assert_eq!(read("@a@b.c", found), Some(7));
        assert_eq!(read("@z@b.c", found), None);
        assert_eq!(thousands(1_234_567, false), "1,234,567");
        assert_eq!(thousands(999, true), "999");
    }

    #[test]
    fn the_key_leaves_the_text() {
        let (key, rest) = take_key("ABCDEFGH12345678 aapl,MBG.DEX");
        assert_eq!(key.as_deref(), Some("ABCDEFGH12345678"));
        assert_eq!(rest, "aapl, MBG.DEX");
        assert_eq!(stocks(&rest), ["AAPL", "MBG.DEX"]);
        assert_eq!(take_key("AAPL").0, None);
        assert_eq!(stocks("a a b&c d e f g").len(), 4);
        assert!(stocks("ABCDEFGH12345678").is_empty());
    }

    #[test]
    fn quotes() {
        let reply = json(
            r#"{"Global Quote":{"01. symbol":"X","05. price":"182.3000",
            "07. latest trading day":"2026-12-28","10. change percent":"-0.0400%"}}"#,
        );
        let Reading::Quote(quote) = read_quote(&reply) else {
            panic!();
        };
        assert_eq!(price(quote.price, true), "182,30");
        assert_eq!(change(quote.change, true), "+0,0 %");
        assert_eq!(change(-1.26, false), "-1.3 %");
        for (reply, expected) in [
            (r#"{"Global Quote":{}}"#, Reading::Unknown),
            (r#"{"Error Message":"x"}"#, Reading::Unknown),
            (r#"{"Information":"x"}"#, Reading::Limit),
            (r#"{"Note":"x"}"#, Reading::Limit),
        ] {
            assert_eq!(read_quote(&json(reply)), expected);
        }
    }
}
