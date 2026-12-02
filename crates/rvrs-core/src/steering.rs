//! A target a service steers: the server is the one the service names for this line, and the
//! run measures that server.
//!
//! A node is handed a target and resolves it itself, so the address it checks is the address it
//! probes (`node::Guard::destination`). A steered target adds one step before that: the node asks
//! the service which server would serve its line, takes the host name it names, and that name is
//! resolved and checked as any target's. Nothing a service answers sends a packet anywhere the
//! node's own checks would refuse.
//!
//! Netflix is the one service today (`via: "netflix"`, the build feature `netflix`). fast.com's
//! page names the Open Connect appliances that would serve the line it is opened from. Its API is
//! undocumented: the page loads a script that holds a token, and the token asks
//! `api.fast.com/netflix/speedtest/v2` for the appliances. The node does what the page does,
//! keeps the token for a day, reads the first appliance's host name and never fetches the
//! appliance's URLs, so no speed test runs. The answer's `client` (the asker's address, its ISP
//! and location) is never kept.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::FamilyChoice;

/// A service a target can be steered by, by the word a run's `via` option names it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Netflix,
}

impl Via {
    pub const ALL: [Via; 1] = [Via::Netflix];

    /// The word in a run's options and in a report's `steering.by`.
    pub fn word(self) -> &'static str {
        match self {
            Via::Netflix => "netflix",
        }
    }

    /// The build feature a node needs to follow it. The same word.
    pub fn feature(self) -> &'static str {
        self.word()
    }

    /// The service as a sentence names it.
    pub fn prose(self) -> &'static str {
        match self {
            Via::Netflix => "Netflix steering",
        }
    }

    pub fn parse(word: &str) -> Option<Via> {
        Via::ALL.into_iter().find(|via| via.word() == word)
    }
}

/// What a report says about a steered target: which service named the server, the server's host
/// name and place as the service gave them, or why no server was named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Steering {
    /// The service, by its `via` word.
    pub by: String,
    /// The host name the service named. None when it named none.
    #[serde(default)]
    pub host: Option<String>,
    /// The server's place as the service gave it: "Aarhus, DK".
    #[serde(default)]
    pub place: Option<String>,
    /// Why no server was named: `unavailable` or `none`. Absent when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

impl Steering {
    pub fn named(via: Via, steered: &Steered) -> Steering {
        Steering {
            by: via.word().into(),
            host: Some(steered.host.clone()),
            place: steered.place.clone(),
            failed: None,
        }
    }

    pub fn missed(via: Via, missed: Missed) -> Steering {
        Steering {
            by: via.word().into(),
            host: None,
            place: None,
            failed: Some(missed.word().into()),
        }
    }
}

/// The server a service named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steered {
    pub host: String,
    pub place: Option<String>,
}

/// Why a service named no server. Either way no probe was sent, so the run measured nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missed {
    /// The service didn't answer in time, answered with an error, or in a shape this version
    /// doesn't read.
    Unavailable,
    /// It answered and named no server the node takes.
    None,
}

impl Missed {
    pub fn word(self) -> &'static str {
        match self {
            Missed::Unavailable => "unavailable",
            Missed::None => "none",
        }
    }

    /// The run's error.
    pub fn sentence(self, via: Via) -> &'static str {
        match (via, self) {
            (Via::Netflix, Missed::Unavailable) => "fast.com didn't answer.",
            (Via::Netflix, Missed::None) => "fast.com named no Open Connect appliance.",
        }
    }
}

/// The longest the asks may take, whatever the run's own deadline leaves.
pub const DISCOVERY_AT_MOST: Duration = Duration::from_secs(10);

/// fast.com's page, which loads the script that holds the token.
const NETFLIX_PAGE: &str = "https://fast.com/";
/// The API the page asks for the appliances.
const NETFLIX_API: &str = "https://api.fast.com/netflix/speedtest/v2";
/// Every Open Connect appliance's host name ends in this. A host the answer names that doesn't is
/// never taken.
pub const APPLIANCE_SUFFIX: &str = ".oca.nflxvideo.net";
/// How long a token read from the page is used before the page is read again.
const TOKEN_KEPT: Duration = Duration::from_secs(86_400);
/// The appliances asked for. The first one the node takes is the one it measures.
const URL_COUNT: u32 = 5;

/// Asks fast.com which appliance would serve this line. One per node, so the token is read once a
/// day and not once a run.
pub struct Netflix {
    page: String,
    api: String,
    https_only: bool,
    token: Mutex<Option<(String, Instant)>>,
}

impl Default for Netflix {
    fn default() -> Self {
        Netflix::new()
    }
}

impl Netflix {
    pub fn new() -> Netflix {
        Netflix {
            page: NETFLIX_PAGE.into(),
            api: NETFLIX_API.into(),
            https_only: true,
            token: Mutex::new(None),
        }
    }

    /// The server fast.com names for this line, asked over `family`, within `within` and never
    /// longer than [`DISCOVERY_AT_MOST`].
    pub fn discover(&self, family: FamilyChoice, within: Duration) -> Result<Steered, Missed> {
        let started = Instant::now();
        let budget = within.min(DISCOVERY_AT_MOST);
        let left = || budget.saturating_sub(started.elapsed());
        let agent = |timeout: Duration| -> ureq::Agent {
            ureq::Agent::config_builder()
                .timeout_global(Some(timeout))
                .https_only(self.https_only)
                .max_redirects(0)
                .ip_family(match family {
                    FamilyChoice::Auto => ureq::config::IpFamily::Any,
                    FamilyChoice::V4 => ureq::config::IpFamily::Ipv4Only,
                    FamilyChoice::V6 => ureq::config::IpFamily::Ipv6Only,
                })
                .build()
                .into()
        };

        let kept = self
            .token
            .lock()
            .ok()
            .and_then(|kept| kept.clone())
            .filter(|(_, at)| at.elapsed() < TOKEN_KEPT);
        let token = match kept {
            Some((token, _)) => token,
            None => {
                let token = self.read_token(&agent, &left)?;
                if let Ok(mut kept) = self.token.lock() {
                    *kept = Some((token.clone(), Instant::now()));
                }
                token
            }
        };

        let url = format!("{}?https=true&token={token}&urlCount={URL_COUNT}", self.api);
        let text = get(&agent(left()), &url, &left).inspect_err(|_| {
            // A token the API stopped taking is read again on the next run.
            if let Ok(mut kept) = self.token.lock() {
                *kept = None;
            }
        })?;
        appliance(&text)
    }

    /// Reads the token from the page's script, as the page itself does.
    fn read_token(
        &self,
        agent: &impl Fn(Duration) -> ureq::Agent,
        left: &impl Fn() -> Duration,
    ) -> Result<String, Missed> {
        let page = get(&agent(left()), &self.page, left)?;
        let script = script_name(&page).ok_or(Missed::Unavailable)?;
        let base = self.page.trim_end_matches('/');
        let source = get(&agent(left()), &format!("{base}/{script}"), left)?;
        token_in(&source).ok_or(Missed::Unavailable)
    }
}

/// One GET, its body as text, or `Unavailable` for no answer in time, an error or a status other
/// than 200.
fn get(agent: &ureq::Agent, url: &str, left: &impl Fn() -> Duration) -> Result<String, Missed> {
    if left().is_zero() {
        return Err(Missed::Unavailable);
    }
    let mut response = agent.get(url).call().map_err(|_| Missed::Unavailable)?;
    if response.status() != 200 {
        return Err(Missed::Unavailable);
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| Missed::Unavailable)?;
    Ok(text_of(bytes))
}

/// The body as text. fast.com's API answers a place such as "Århus" in Latin-1 and not UTF-8, so
/// a body that isn't UTF-8 is read as Latin-1.
fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|error| {
        error
            .into_bytes()
            .iter()
            .map(|&byte| byte as char)
            .collect()
    })
}

/// The page's script, `app-<letters and digits>.js`.
fn script_name(page: &str) -> Option<String> {
    let mut from = 0;
    while let Some(found) = page[from..].find("app-") {
        let start = from + found;
        let rest = &page[start + 4..];
        let name: String = rest
            .chars()
            .take_while(|letter| letter.is_ascii_alphanumeric())
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with(".js") {
            return Some(format!("app-{name}.js"));
        }
        from = start + 4;
    }
    None
}

/// The token in the script: `token:"<letters and digits>"`.
fn token_in(script: &str) -> Option<String> {
    let start = script.find("token:\"")? + "token:\"".len();
    let token: String = script[start..]
        .chars()
        .take_while(|letter| letter.is_ascii_alphanumeric())
        .collect();
    (!token.is_empty() && script[start + token.len()..].starts_with('"')).then_some(token)
}

/// The first appliance the answer names whose host is an Open Connect appliance's. Only
/// `targets` is read, so the answer's `client` is never kept.
fn appliance(text: &str) -> Result<Steered, Missed> {
    let answer: Value = serde_json::from_str(text).map_err(|_| Missed::Unavailable)?;
    let targets = answer
        .get("targets")
        .and_then(Value::as_array)
        .ok_or(Missed::Unavailable)?;
    targets
        .iter()
        .find_map(|target| {
            let host = host_of(target.get("name")?.as_str()?)?;
            let location = target.get("location");
            let field = |name: &str| {
                location
                    .and_then(|location| location.get(name))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            };
            let place = match (field("city"), field("country")) {
                (Some(city), Some(country)) => Some(format!("{city}, {country}")),
                (Some(city), None) => Some(city.to_string()),
                (None, Some(country)) => Some(country.to_string()),
                (None, None) => None,
            };
            Some(Steered { host, place })
        })
        .ok_or(Missed::None)
}

/// The host of an appliance's URL, when it is one: `https://<host>[:port]/…` with a host of
/// letters, digits, hyphens and dots that ends in [`APPLIANCE_SUFFIX`].
fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host: String = rest
        .chars()
        .take_while(|letter| !matches!(letter, '/' | ':' | '?' | '#'))
        .collect::<String>()
        .to_ascii_lowercase();
    let shaped = host.len() <= 253
        && host
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '.'));
    (shaped && host.ends_with(APPLIANCE_SUFFIX) && host.len() > APPLIANCE_SUFFIX.len())
        .then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A stand-in for fast.com: answers each path with a status and a body, or waits `stall`
    /// before answering, and counts the requests.
    fn stand_in(
        answer: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
        stall: Duration,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buffer = [0u8; 4096];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                counted.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(stall);
                let (status, body) = answer(&path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (base, asked)
    }

    fn netflix(base: &str) -> Netflix {
        Netflix {
            page: format!("{base}/"),
            api: format!("{base}/netflix/speedtest/v2"),
            https_only: false,
            token: Mutex::new(None),
        }
    }

    const PAGE: &str = r#"<html><script src="/app-0bffe1.js"></script></html>"#;
    const SCRIPT: &str = r#"var a={https:!0,token:"YXNkZmFzZGxm",urlCount:5};"#;

    fn answer_with(targets: &'static str) -> impl Fn(&str) -> (u16, String) + Send + Sync {
        move |path: &str| {
            if path == "/" {
                (200, PAGE.into())
            } else if path == "/app-0bffe1.js" {
                (200, SCRIPT.into())
            } else if path.starts_with("/netflix/speedtest/v2?https=true&token=YXNkZmFzZGxm") {
                (
                    200,
                    format!(
                        r#"{{"client":{{"ip":"203.0.113.7","asn":"64500","isp":"Example","location":{{"city":"Aarhus","country":"DK"}}}},"targets":{targets}}}"#
                    ),
                )
            } else {
                (404, String::new())
            }
        }
    }

    #[test]
    fn the_page_names_its_script_and_the_script_its_token() {
        assert_eq!(script_name(PAGE).as_deref(), Some("app-0bffe1.js"));
        assert_eq!(script_name("<a href=\"app-.js\">app-x</a>"), None);
        assert_eq!(token_in(SCRIPT).as_deref(), Some("YXNkZmFzZGxm"));
        assert_eq!(token_in("token:\"\""), None);
        assert_eq!(token_in("token:\"abc"), None);
    }

    #[test]
    fn only_an_appliance_under_the_suffix_is_taken() {
        assert_eq!(
            host_of("https://ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net/speedtest?c=dk"),
            Some("ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net".into())
        );
        assert_eq!(host_of("http://a.1.oca.nflxvideo.net/speedtest"), None);
        assert_eq!(host_of("https://oca.nflxvideo.net.example.com/"), None);
        assert_eq!(host_of("https://example.com/a.oca.nflxvideo.net"), None);
        assert_eq!(host_of("https://.oca.nflxvideo.net/"), None);
        assert_eq!(host_of("https://192.0.2.1/speedtest"), None);
        assert_eq!(host_of("https://a b.oca.nflxvideo.net/"), None);
    }

    #[test]
    fn the_first_appliance_is_measured_and_the_client_is_never_kept() {
        let (base, _) = stand_in(
            answer_with(
                r#"[{"name":"https://evil.example.com/speedtest","location":{"city":"Elsewhere","country":"US"}},
                    {"name":"https://ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net/speedtest?c=dk&n=64500","location":{"city":"Aarhus","country":"DK"}},
                    {"name":"https://ipv4-c002-xyz002-example-isp.1.oca.nflxvideo.net/speedtest","location":{"city":"Billund","country":"DK"}}]"#,
            ),
            Duration::ZERO,
        );
        let steered = netflix(&base)
            .discover(FamilyChoice::V4, Duration::from_secs(5))
            .unwrap();
        assert_eq!(
            steered,
            Steered {
                host: "ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net".into(),
                place: Some("Aarhus, DK".into()),
            }
        );
        let steering = serde_json::to_string(&Steering::named(Via::Netflix, &steered)).unwrap();
        assert!(!steering.contains("203.0.113.7"));
        assert!(!steering.contains("client"));
        assert!(!steering.contains("failed"));
    }

    #[test]
    fn no_appliance_is_none_and_a_broken_answer_is_unavailable() {
        let (base, _) = stand_in(
            answer_with(r#"[{"name":"https://evil.example.com/speedtest"}]"#),
            Duration::ZERO,
        );
        assert_eq!(
            netflix(&base).discover(FamilyChoice::Auto, Duration::from_secs(5)),
            Err(Missed::None)
        );
        let (base, _) = stand_in(answer_with(r#""not a list""#), Duration::ZERO);
        assert_eq!(
            netflix(&base).discover(FamilyChoice::Auto, Duration::from_secs(5)),
            Err(Missed::Unavailable)
        );
        let (base, _) = stand_in(|_: &str| (500, String::new()), Duration::ZERO);
        assert_eq!(
            netflix(&base).discover(FamilyChoice::Auto, Duration::from_secs(5)),
            Err(Missed::Unavailable)
        );
        let (base, _) = stand_in(
            |path: &str| {
                if path == "/" {
                    (200, PAGE.into())
                } else {
                    (200, "var a={};".into())
                }
            },
            Duration::ZERO,
        );
        assert_eq!(
            netflix(&base).discover(FamilyChoice::Auto, Duration::from_secs(5)),
            Err(Missed::Unavailable)
        );
    }

    #[test]
    fn the_token_is_read_once_and_kept() {
        let (base, asked) = stand_in(
            answer_with(r#"[{"name":"https://a.1.oca.nflxvideo.net/x"}]"#),
            Duration::ZERO,
        );
        let netflix = netflix(&base);
        for _ in 0..3 {
            assert!(netflix
                .discover(FamilyChoice::Auto, Duration::from_secs(5))
                .is_ok());
        }
        // The page and its script once, then the API three times.
        assert_eq!(asked.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn discovery_ends_within_its_time() {
        let (base, _) = stand_in(
            answer_with(r#"[{"name":"https://a.1.oca.nflxvideo.net/x"}]"#),
            Duration::from_secs(3),
        );
        let started = Instant::now();
        assert_eq!(
            netflix(&base).discover(FamilyChoice::Auto, Duration::from_millis(500)),
            Err(Missed::Unavailable)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn plain_http_is_refused_when_https_is_required() {
        let (base, asked) = stand_in(answer_with("[]"), Duration::ZERO);
        let mut netflix = netflix(&base);
        netflix.https_only = true;
        assert_eq!(
            netflix.discover(FamilyChoice::Auto, Duration::from_secs(2)),
            Err(Missed::Unavailable)
        );
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_place_in_latin_1_is_read() {
        assert_eq!(text_of(b"\xC5rhus C".to_vec()), "Århus C");
        assert_eq!(text_of("Århus C".as_bytes().to_vec()), "Århus C");
    }

    #[test]
    fn a_via_word_is_its_build_feature() {
        assert_eq!(Via::parse("netflix"), Some(Via::Netflix));
        assert_eq!(Via::parse("youtube"), None);
        assert_eq!(Via::Netflix.feature(), "netflix");
        assert_eq!(
            Missed::None.sentence(Via::Netflix),
            "fast.com named no Open Connect appliance."
        );
    }

    /// fast.com itself, from this machine: `cargo test -p rvrs-core live_fast_com -- --ignored`.
    #[test]
    #[ignore = "asks fast.com"]
    fn live_fast_com() {
        let steered = Netflix::new()
            .discover(FamilyChoice::V4, Duration::from_secs(10))
            .unwrap();
        assert!(steered.host.ends_with(APPLIANCE_SUFFIX), "{steered:?}");
        println!("{steered:?}");
    }
}
