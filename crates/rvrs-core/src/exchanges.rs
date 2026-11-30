//! Internet exchanges: which hops answer from an exchange's peering LAN. The rvrs API reads the
//! list from PeeringDB once a day and serves it at `GET /v1/exchanges`
//! (`schema/exchanges/exchanges.schema.json`). rvrs reads it at most once a day into
//! `~/.cache/rvrs/exchanges.json` and matches addresses here, so no hop address leaves the device
//! for it. A node reads none: the API fills the exchange into the runs it stores.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;

/// An internet exchange, as PeeringDB names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    pub name: String,
    #[serde(default)]
    pub city: Option<String>,
    /// ISO 3166-1 alpha-2.
    #[serde(default)]
    pub country: Option<String>,
    /// The exchange's id at PeeringDB.
    #[serde(default)]
    pub peeringdb: Option<u32>,
}

impl Exchange {
    /// The name a group of hops goes by: "DE-CIX Frankfurt · IX".
    pub fn label(&self) -> String {
        format!("{} \u{00B7} IX", self.name)
    }

    /// The exchange's page at PeeringDB.
    pub fn link(&self) -> Option<String> {
        self.peeringdb
            .map(|id| format!("https://www.peeringdb.com/ix/{id}"))
    }
}

/// The list as the API serves it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct List {
    #[serde(default)]
    pub fetched_at: Option<String>,
    #[serde(default)]
    pub exchanges: Vec<Entry>,
}

/// One exchange with its peering LAN prefixes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub peeringdb: Option<u32>,
    pub name: String,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub prefixes: Vec<String>,
}

/// The list ready to match against: every prefix parsed, longest first.
#[derive(Debug, Clone, Default)]
pub struct Table {
    prefixes: Vec<(IpAddr, u8, usize)>,
    exchanges: Vec<Exchange>,
}

impl Table {
    pub fn of(list: &List) -> Self {
        let mut table = Table::default();
        for entry in &list.exchanges {
            let index = table.exchanges.len();
            table.exchanges.push(Exchange {
                name: entry.name.clone(),
                city: entry.city.clone(),
                country: entry.country.clone(),
                peeringdb: entry.peeringdb,
            });
            for prefix in &entry.prefixes {
                if let Some((network, length)) = parse_prefix(prefix) {
                    table.prefixes.push((network, length, index));
                }
            }
        }
        table
            .prefixes
            .sort_by_key(|(_, length, _)| std::cmp::Reverse(*length));
        table
    }

    /// The exchange whose peering LAN holds the address: the longest prefix that does.
    pub fn find(&self, address: IpAddr) -> Option<&Exchange> {
        self.prefixes
            .iter()
            .find(|(network, length, _)| holds(*network, *length, address))
            .map(|(_, _, index)| &self.exchanges[*index])
    }

    pub fn is_empty(&self) -> bool {
        self.prefixes.is_empty()
    }
}

fn parse_prefix(text: &str) -> Option<(IpAddr, u8)> {
    let (address, length) = text.split_once('/')?;
    let address: IpAddr = address.trim().parse().ok()?;
    let length: u8 = length.trim().parse().ok()?;
    let most = if address.is_ipv4() { 32 } else { 128 };
    (length <= most).then_some((address, length))
}

fn holds(network: IpAddr, length: u8, address: IpAddr) -> bool {
    match (network, address) {
        (IpAddr::V4(network), IpAddr::V4(address)) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(length)).unwrap_or(0);
            u32::from(network) & mask == u32::from(address) & mask
        }
        (IpAddr::V6(network), IpAddr::V6(address)) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(length)).unwrap_or(0);
            u128::from(network) & mask == u128::from(address) & mask
        }
        _ => false,
    }
}

/// How long a list read from the API is used before it is read again.
const LIFETIME: u64 = 24 * 3600;

#[derive(Serialize, Deserialize)]
struct Cached {
    stored_at: u64,
    #[serde(default)]
    etag: Option<String>,
    list: List,
}

static ENABLED: AtomicBool = AtomicBool::new(true);

/// A node reads no list: the API fills the exchange into the runs it stores.
pub fn disable() {
    ENABLED.store(false, Ordering::Relaxed);
}

fn cache_path() -> PathBuf {
    paths::cache_dir().join("exchanges.json")
}

fn api() -> String {
    std::env::var("RVRS_API")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://api.rvrs.dev".to_string())
        .trim_end_matches('/')
        .to_string()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The table to match against: the list kept on this device, read again from the API once a
/// day. When the API doesn't answer, the list kept is used however old it is. None when there is
/// no list at all, or this is a node.
pub fn load() -> Option<Table> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let path = cache_path();
    let cached: Option<Cached> = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(cached) = &cached {
        if now().saturating_sub(cached.stored_at) < LIFETIME {
            return Some(Table::of(&cached.list));
        }
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = agent.get(&format!("{}/v1/exchanges", api()));
    if let Some(etag) = cached.as_ref().and_then(|cached| cached.etag.clone()) {
        request = request.header("If-None-Match", &etag);
    }
    let fresh = match request.call() {
        Ok(response) if response.status() == 304 => cached.map(|mut cached| {
            cached.stored_at = now();
            cached
        }),
        Ok(mut response) if response.status() == 200 => {
            let etag = response
                .headers()
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            response
                .body_mut()
                .read_to_string()
                .ok()
                .and_then(|text| serde_json::from_str::<List>(&text).ok())
                .map(|list| Cached {
                    stored_at: now(),
                    etag,
                    list,
                })
        }
        _ => return cached.map(|cached| Table::of(&cached.list)),
    };
    let fresh = fresh?;
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Ok(text) = serde_json::to_vec(&fresh) {
        let _ = std::fs::write(&path, text);
    }
    Some(Table::of(&fresh.list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> List {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schema/exchanges/list.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn an_address_on_a_peering_lan_is_at_its_exchange() {
        let table = Table::of(&fixture());
        let at = |address: &str| table.find(address.parse().unwrap()).map(|x| x.name.clone());
        assert_eq!(at("80.81.194.25").as_deref(), Some("DE-CIX Frankfurt"));
        assert_eq!(at("80.81.199.255").as_deref(), Some("DE-CIX Frankfurt"));
        assert_eq!(at("80.81.200.1"), None);
        assert_eq!(
            at("2001:7f8::1a27:0:1").as_deref(),
            Some("DE-CIX Frankfurt")
        );
        assert_eq!(at("2001:7f8:1::a500:6939:1").as_deref(), Some("AMS-IX"));
        assert_eq!(at("195.66.226.10").as_deref(), Some("LINX LON1"));
        assert_eq!(at("1.1.1.1"), None);
        let decix = table.find("80.81.194.25".parse().unwrap()).unwrap();
        assert_eq!(decix.label(), "DE-CIX Frankfurt \u{00B7} IX");
        assert_eq!(
            decix.link().as_deref(),
            Some("https://www.peeringdb.com/ix/31")
        );
    }

    #[test]
    fn the_longest_prefix_wins() {
        let list = List {
            fetched_at: None,
            exchanges: vec![
                Entry {
                    peeringdb: Some(1),
                    name: "Wide".into(),
                    city: None,
                    country: None,
                    prefixes: vec!["10.0.0.0/8".into()],
                },
                Entry {
                    peeringdb: Some(2),
                    name: "Narrow".into(),
                    city: None,
                    country: None,
                    prefixes: vec![
                        "10.1.0.0/16".into(),
                        "not a prefix".into(),
                        "10.0.0.0/40".into(),
                    ],
                },
            ],
        };
        let table = Table::of(&list);
        assert_eq!(
            table.find("10.1.2.3".parse().unwrap()).unwrap().name,
            "Narrow"
        );
        assert_eq!(
            table.find("10.2.2.3".parse().unwrap()).unwrap().name,
            "Wide"
        );
    }
}
