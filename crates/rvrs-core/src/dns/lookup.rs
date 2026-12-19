//! Asks the device's resolver, the public resolvers and, after walking the delegation from the
//! root, the zone's own server. Every source is a snapshot with its own timestamp. The walk is
//! the app's (`DNSLookup.swift`): referrals followed from the root, DS at each parent, DNSKEY
//! and RRSIG at the zone. The DNSSEC verdict says which records are present. Nothing is
//! validated.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::client::{self, Question, Reply};
use super::message::{rcode_name, type_name, types, Response};
use super::result::{DelegationStep, Dnssec, SourceKind, SourceResult};
use crate::{format, is_private};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Resolver {
    pub label: String,
    pub address: IpAddr,
}

impl Resolver {
    fn new(label: &str, address: [u8; 4]) -> Self {
        Self {
            label: label.to_string(),
            address: IpAddr::from(address),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub public_resolvers: Vec<Resolver>,
    /// Resolvers of the person's own, asked beside the public ones.
    pub own_resolvers: Vec<Resolver>,
    /// The device's resolvers. None reads them from `/etc/resolv.conf`.
    pub device_resolvers: Option<Vec<IpAddr>>,
    /// Where the walk starts. The root servers, unless a test stands in for them.
    pub roots: Vec<(String, IpAddr)>,
    pub timeout: Duration,
    /// The types every source is asked for. HTTPS carries the modern service binding.
    pub types: Vec<u16>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            public_resolvers: vec![
                Resolver::new("Cloudflare", [1, 1, 1, 1]),
                Resolver::new("Google", [8, 8, 8, 8]),
                Resolver::new("Quad9", [9, 9, 9, 9]),
            ],
            own_resolvers: Vec::new(),
            device_resolvers: None,
            // A few root servers. The walk starts at the first one that answers.
            roots: vec![
                (
                    "a.root-servers.net".to_string(),
                    IpAddr::from([198, 41, 0, 4]),
                ),
                (
                    "b.root-servers.net".to_string(),
                    IpAddr::from([170, 247, 170, 2]),
                ),
                (
                    "c.root-servers.net".to_string(),
                    IpAddr::from([192, 33, 4, 12]),
                ),
                (
                    "d.root-servers.net".to_string(),
                    IpAddr::from([199, 7, 91, 13]),
                ),
            ],
            timeout: Duration::from_secs(3),
            types: vec![
                types::A,
                types::AAAA,
                types::CNAME,
                types::MX,
                types::TXT,
                types::NS,
                types::SOA,
                types::HTTPS,
                types::CAA,
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DnsEvent {
    /// How many sources will answer.
    Plan(usize),
    Source(SourceResult),
    Step(DelegationStep),
    Dnssec(Dnssec, String),
    Finished,
    /// The person stopped the lookup. What had answered by then stands.
    Stopped,
    Failed(String),
}

/// The name as every server is asked for it: lower case, no dots at the ends.
pub fn normalize(domain: &str) -> String {
    domain.trim().trim_matches('.').to_lowercase()
}

/// The resolvers this device is using right now, read from `/etc/resolv.conf`.
pub fn device_resolvers() -> Vec<IpAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .map(|text| parse_resolv_conf(&text))
        .unwrap_or_default()
}

pub fn parse_resolv_conf(text: &str) -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("nameserver") {
            continue;
        }
        // A link-local IPv6 resolver carries its interface after a percent sign.
        let Some(address) = parts
            .next()
            .and_then(|text| text.split('%').next())
            .and_then(|text| text.parse().ok())
        else {
            continue;
        };
        if !found.contains(&address) {
            found.push(address);
        }
    }
    found
}

/// Runs the lookup and reports through `events`. Blocks until every source has answered or
/// given up; run it on its own thread. Setting `stop` ends the walk early and the run with `Stopped`.
pub fn run(domain: &str, options: &Options, events: &Sender<DnsEvent>, stop: &AtomicBool) {
    let name = normalize(domain);
    let device = options
        .device_resolvers
        .clone()
        .unwrap_or_else(device_resolvers);
    let resolvers: Vec<&Resolver> = options
        .public_resolvers
        .iter()
        .chain(&options.own_resolvers)
        .collect();
    let _ = events.send(DnsEvent::Plan(
        usize::from(!device.is_empty()) + resolvers.len() + 1,
    ));

    std::thread::scope(|scope| {
        if let Some(first) = device.first().copied() {
            let name = &name;
            scope.spawn(move || {
                // A resolver on a private address is the router, or something standing in for it.
                let label = if is_private(first) {
                    "Router".to_string()
                } else {
                    first.to_string()
                };
                let source = ask_source(SourceKind::Device, &label, first, name, true, options);
                let _ = events.send(DnsEvent::Source(source));
            });
        }
        for resolver in resolvers {
            let name = &name;
            scope.spawn(move || {
                let source = ask_source(
                    SourceKind::Public,
                    &resolver.label,
                    resolver.address,
                    name,
                    true,
                    options,
                );
                let _ = events.send(DnsEvent::Source(source));
            });
        }
        let name = &name;
        scope.spawn(move || walk_delegation(name, options, events, stop));
    });
    let _ = events.send(if stop.load(Ordering::Relaxed) {
        DnsEvent::Stopped
    } else {
        DnsEvent::Finished
    });
}

/// Every record type against one server, each question on its own thread. A question that
/// fails is recorded for its type and leaves the others standing.
pub fn ask_source(
    kind: SourceKind,
    label: &str,
    server: IpAddr,
    name: &str,
    recursive: bool,
    options: &Options,
) -> SourceResult {
    source_of(
        kind,
        label,
        server,
        &ask_types(server, name, recursive, options),
    )
}

/// What each record type's question got from one server, by type.
type Replies = Vec<(u16, Result<Reply, client::ClientError>)>;

fn ask_types(server: IpAddr, name: &str, recursive: bool, options: &Options) -> Replies {
    let mut replies: Replies = std::thread::scope(|scope| {
        let handles: Vec<_> = options
            .types
            .iter()
            .map(|type_code| {
                let type_code = *type_code;
                scope.spawn(move || {
                    (
                        type_code,
                        client::query(&Question::new(
                            name,
                            type_code,
                            server,
                            recursive,
                            options.timeout,
                        )),
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    replies.sort_by_key(|(type_code, _)| *type_code);
    replies
}

/// One source from the replies to its questions.
fn source_of(kind: SourceKind, label: &str, server: IpAddr, replies: &Replies) -> SourceResult {
    let mut source = SourceResult::new(kind, label, &server.to_string());
    let mut fastest: Option<Duration> = None;
    let mut first_error: Option<String> = None;
    for (type_code, outcome) in replies {
        match outcome {
            Ok(reply) => {
                fastest = Some(fastest.map_or(reply.rtt, |best| best.min(reply.rtt)));
                let response = &reply.response;
                if response.rcode != 0 {
                    source
                        .failures
                        .insert(type_name(*type_code), rcode_name(response.rcode));
                }
                source.authentic_data |= response.authentic_data();
                source.is_authoritative |= response.is_authoritative();
                for record in &response.records {
                    // A recursive answer's authority section repeats SOA and NS. Keep the answer
                    // section and the signatures.
                    let wanted = record.section == super::Section::Answer
                        || record.type_code == types::RRSIG
                        || kind == SourceKind::Authoritative;
                    if wanted && !source.records.contains(record) {
                        source.records.push(record.clone());
                    }
                }
            }
            Err(error) => {
                first_error.get_or_insert_with(|| error.to_string());
            }
        }
    }
    match fastest {
        Some(rtt) => source.rtt_ms = Some(format::ms_value(rtt)),
        None => source.error = first_error,
    }
    source
}

/// Whether the zone's answers for the name carry signatures, from the replies to every type. A
/// reply counts when it is NOERROR, with records or without (NODATA), or NXDOMAIN, and a signed
/// negative answer counts by the RRSIG over its SOA or NSEC. `None` when no reply counts: every
/// question timed out or came back SERVFAIL, REFUSED or the like, which shows nothing either way.
fn signature_evidence(replies: &Replies) -> Option<bool> {
    let usable: Vec<&Reply> = replies
        .iter()
        .filter_map(|(_, outcome)| outcome.as_ref().ok())
        .filter(|reply| matches!(reply.response.rcode, rcodes::NOERROR | rcodes::NXDOMAIN))
        .collect();
    (!usable.is_empty()).then(|| {
        usable.iter().any(|reply| {
            reply
                .response
                .records
                .iter()
                .any(|record| record.type_code == types::RRSIG)
        })
    })
}

/// Whether the zone serves DNSKEY records, from the reply to its DNSKEY question. `None` for no
/// reply or a reply other than NOERROR, which says nothing about the keys.
fn key_evidence(outcome: Result<Reply, client::ClientError>) -> Option<bool> {
    outcome
        .ok()
        .filter(|reply| reply.response.rcode == rcodes::NOERROR)
        .map(|reply| {
            reply
                .response
                .answers()
                .any(|record| record.type_code == types::DNSKEY)
        })
}

/// The two response codes that state something about the name.
mod rcodes {
    pub const NOERROR: u16 = 0;
    pub const NXDOMAIN: u16 = 3;
}

/// Root, TLD, zone: referrals followed down, then the zone's own answers. DS at each parent and
/// RRSIGs along the way give the DNSSEC verdict. A walk that can't finish says where it
/// stopped and leaves the other sources' answers standing.
fn walk_delegation(name: &str, options: &Options, events: &Sender<DnsEvent>, stop: &AtomicBool) {
    let ask = |question_name: &str, type_code: u16, server: IpAddr, recursive: bool| {
        client::query(&Question::new(
            question_name,
            type_code,
            server,
            recursive,
            options.timeout,
        ))
    };
    let unknown = || {
        let _ = events.send(DnsEvent::Dnssec(
            Dnssec::Unknown,
            "Couldn't check every step of the delegation.".to_string(),
        ));
    };

    let mut zone = ".".to_string();
    let mut candidates: Vec<(String, IpAddr)> = options.roots.clone();
    let mut steps: Vec<DelegationStep> = Vec::new();
    let mut final_zone = name.to_string();
    let mut authoritative: Option<(String, IpAddr)> = None;

    for _ in 0..8 {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut step: Option<DelegationStep> = None;
        let mut referral: Option<(String, Vec<(String, IpAddr)>)> = None;
        for (server_name, address) in candidates.iter().take(3) {
            let mut attempt = DelegationStep::new(&zone, server_name, &address.to_string());
            let reply = match ask(name, types::NS, *address, false) {
                Ok(reply) => reply,
                Err(error) => {
                    attempt.error = Some(error.to_string());
                    steps.push(attempt.clone());
                    let _ = events.send(DnsEvent::Step(attempt));
                    continue;
                }
            };
            let response = reply.response;
            attempt.rtt_ms = Some(format::ms_value(reply.rtt));
            attempt.signed = response
                .records
                .iter()
                .any(|record| record.type_code == types::RRSIG);
            let is_authoritative = response.is_authoritative();
            let nameservers: Vec<_> = if is_authoritative {
                response.answers().collect::<Vec<_>>()
            } else {
                response.authority().collect::<Vec<_>>()
            }
            .into_iter()
            .filter(|record| record.type_code == types::NS)
            .collect();
            let zone_name = if zone == "." { "" } else { zone.as_str() };
            if is_authoritative
                || nameservers.is_empty()
                || nameservers
                    .first()
                    .is_some_and(|record| record.name == zone_name)
            {
                // This server holds the name, or has nothing further to delegate: the walk ends here.
                attempt.nameservers = nameservers
                    .iter()
                    .map(|record| record.value.clone())
                    .collect();
                final_zone = if is_authoritative {
                    answering_zone(&response, name, &zone)
                } else {
                    zone.clone()
                };
                authoritative = Some((server_name.clone(), *address));
                step = Some(attempt);
                break;
            }
            let child = nameservers[0].name.clone();
            attempt.next_zone = Some(child.clone());
            attempt.nameservers = nameservers
                .iter()
                .map(|record| record.value.clone())
                .collect();
            attempt.ds_present = Some(
                response
                    .authority()
                    .any(|record| record.type_code == types::DS && record.name == child),
            );
            let mut glued: Vec<(String, IpAddr)> = Vec::new();
            for nameserver in &nameservers {
                let glue = response
                    .additional()
                    .find(|record| record.type_code == types::A && record.name == nameserver.value);
                if let Some(address) = glue.and_then(|record| record.value.parse().ok()) {
                    glued.push((nameserver.value.clone(), address));
                }
            }
            if glued.is_empty() {
                // No glue: the nameservers live outside the zone. Resolve a couple of them
                // through a public resolver.
                let helper = options
                    .public_resolvers
                    .first()
                    .map_or(IpAddr::from([1, 1, 1, 1]), |resolver| resolver.address);
                for nameserver in nameservers.iter().take(2) {
                    let address = ask(&nameserver.value, types::A, helper, true)
                        .ok()
                        .and_then(|reply| {
                            reply
                                .response
                                .answers()
                                .find(|record| record.type_code == types::A)
                                .and_then(|record| record.value.parse().ok())
                        });
                    if let Some(address) = address {
                        glued.push((nameserver.value.clone(), address));
                    }
                }
            }
            referral = Some((child, glued));
            step = Some(attempt);
            break;
        }
        let Some(step) = step else {
            // None of this zone's servers answered.
            return unknown();
        };
        steps.push(step.clone());
        let _ = events.send(DnsEvent::Step(step));
        let Some((child, servers)) = referral else {
            break;
        };
        if servers.is_empty() {
            let mut lost = DelegationStep::new(&child, "", "");
            lost.error = Some(format!("No nameserver answered for {child}."));
            let _ = events.send(DnsEvent::Step(lost));
            return unknown();
        }
        zone = child;
        candidates = servers;
    }

    let Some((server_name, address)) = authoritative else {
        return unknown();
    };
    let replies = ask_types(address, name, false, options);
    let answers_signed = signature_evidence(&replies);
    let mut source = source_of(SourceKind::Authoritative, &server_name, address, &replies);
    source.is_authoritative = true;
    let _ = events.send(DnsEvent::Source(source));

    let keys = key_evidence(ask(&final_zone, types::DNSKEY, address, false));
    let (status, detail) = dnssec_verdict(&steps, &final_zone, keys, answers_signed);
    let _ = events.send(DnsEvent::Dnssec(status, detail));
}

/// DNSSEC from the walk: the last referral must carry a DS, the zone must publish DNSKEY and sign
/// its answers. `keys` and `answers_signed` are `None` when the zone's server gave no usable
/// answer, which leaves the chain unknown and never broken.
fn dnssec_verdict(
    steps: &[DelegationStep],
    zone: &str,
    keys: Option<bool>,
    answers_signed: Option<bool>,
) -> (Dnssec, String) {
    let last_referral = steps.iter().rev().find(|step| step.next_zone.is_some());
    let unsigned_parent = steps.iter().find(|step| step.ds_present == Some(false));
    let ds_at_parent = last_referral.is_some_and(|step| step.ds_present == Some(true));
    let root = |name: &str| {
        if name == "." {
            "The root".to_string()
        } else {
            name.to_string()
        }
    };
    if let Some((parent, child)) =
        unsigned_parent.and_then(|step| Some((step, step.next_zone.as_deref()?)))
    {
        return (
            Dnssec::Unsigned,
            format!(
                "{} publishes no DS for {child}, so the chain stops there.",
                root(&parent.zone)
            ),
        );
    }
    if !ds_at_parent {
        return (
            Dnssec::Unknown,
            "Couldn't check every step of the delegation.".to_string(),
        );
    }
    match (keys, answers_signed) {
        (None, _) => (
            Dnssec::Unknown,
            format!("Couldn't ask {zone} for its DNSKEY records, so the chain wasn't checked."),
        ),
        (Some(false), _) => (
            Dnssec::Broken,
            format!("The parent publishes a DS but {zone} serves no DNSKEY. Validating resolvers fail this name."),
        ),
        (Some(true), None) => (
            Dnssec::Unknown,
            format!("Couldn't read {zone}'s answer for this name, so its signatures weren't checked."),
        ),
        (Some(true), Some(false)) => (
            Dnssec::Broken,
            "The zone publishes keys but its answers carry no signatures.".to_string(),
        ),
        (Some(true), Some(true)) => {
            let parent = last_referral.map_or("The parent".to_string(), |step| root(&step.zone));
            (
                Dnssec::Signed,
                format!("{parent} publishes a DS for {zone}, the zone serves its DNSKEY records and its answers are signed. A validating resolver can check every step."),
            )
        }
    }
}

/// The zone an authoritative server answered `name` from. NS records in the answer name it when
/// `name` is the zone's apex. For a name below the apex the answer has none, and the SOA in the
/// authority section names the zone. Without either it is `referred`, the zone the last referral
/// named, and never `name` itself: a host name serves no DNSKEY, so asking it for one would read
/// as a broken chain. The zone that holds `name` is `referred` or a zone below it, so a record
/// about another name or a zone above the referral is passed over. When `name` is an alias, the
/// authority section speaks for the alias's target, so the zone is `referred`.
fn answering_zone(response: &Response, name: &str, referred: &str) -> String {
    let referred = if referred == "." { "" } else { referred };
    let aliased = response
        .answers()
        .any(|record| record.type_code == types::CNAME && record.name.eq_ignore_ascii_case(name));
    if aliased {
        return referred.to_string();
    }
    let holds = |owner: &str| within(name, owner) && within(owner, referred);
    response
        .answers()
        .find(|record| record.type_code == types::NS && holds(&record.name))
        .or_else(|| {
            response
                .authority()
                .find(|record| record.type_code == types::SOA && holds(&record.name))
        })
        .map_or_else(|| referred.to_string(), |record| record.name.clone())
}

/// Whether `name` is `zone` or a name below it, without regard to case. The root is "".
fn within(name: &str, zone: &str) -> bool {
    zone.is_empty()
        || name.eq_ignore_ascii_case(zone)
        || name.len().checked_sub(zone.len() + 1).is_some_and(|at| {
            name.as_bytes()[at] == b'.' && name[at + 1..].eq_ignore_ascii_case(zone)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::message::tests::{name_data, Builder};
    use crate::dns::message::{parse, Presentation, Section};

    fn reply(build: Builder) -> Response {
        parse(&build.build(), Presentation::App).unwrap()
    }

    #[test]
    fn a_name_below_the_apex_is_checked_in_the_zone_that_holds_it() {
        // What a zone's server answers for NS of a host name: authoritative, no answer, the SOA.
        let soa = [
            name_data("ns.example.org"),
            name_data("hostmaster.example.org"),
            vec![0; 20],
        ]
        .concat();
        let nodata = reply(
            Builder::new(1, 0x8400, "www.example.org", types::NS).record(
                Section::Authority,
                "example.org",
                types::SOA,
                3600,
                &soa,
            ),
        );
        assert_eq!(
            answering_zone(&nodata, "www.example.org", "example.org"),
            "example.org"
        );
        // The SOA names the zone also where the last referral named a parent of it.
        assert_eq!(
            answering_zone(&nodata, "www.example.org", "org"),
            "example.org"
        );

        // The apex: the NS records in the answer name the zone.
        let apex = reply(Builder::new(1, 0x8400, "example.org", types::NS).record(
            Section::Answer,
            "example.org",
            types::NS,
            3600,
            &name_data("ns.example.org"),
        ));
        assert_eq!(answering_zone(&apex, "example.org", "org"), "example.org");

        // An alias with nothing about the zone, and a SOA about the alias's target: the zone the
        // last referral named stands.
        let alias = reply(
            Builder::new(1, 0x8400, "www.example.org", types::NS)
                .record(
                    Section::Answer,
                    "www.example.org",
                    types::CNAME,
                    300,
                    &name_data("edge.example.net"),
                )
                .record(Section::Authority, "example.net", types::SOA, 3600, &soa),
        );
        assert_eq!(
            answering_zone(&alias, "www.example.org", "example.org"),
            "example.org"
        );
        assert_eq!(answering_zone(&alias, "notexample.org", "org"), "org");
    }

    #[test]
    fn an_alias_in_a_child_zone_is_checked_in_the_child() {
        // sub.example.org is delegated from example.org. Its server answers NS of an alias in it
        // with the CNAME, and the authority section holds the target's zone, example.org.
        let soa = [
            name_data("ns.example.org"),
            name_data("hostmaster.example.org"),
            vec![0; 20],
        ]
        .concat();
        let alias = reply(
            Builder::new(1, 0x8400, "www.sub.example.org", types::NS)
                .record(
                    Section::Answer,
                    "www.sub.example.org",
                    types::CNAME,
                    300,
                    &name_data("edge.example.org"),
                )
                .record(Section::Authority, "example.org", types::SOA, 3600, &soa),
        );
        assert_eq!(
            answering_zone(&alias, "www.sub.example.org", "sub.example.org"),
            "sub.example.org"
        );
        // The same SOA without the alias still names no zone above the referral.
        let above = reply(
            Builder::new(1, 0x8400, "www.sub.example.org", types::NS).record(
                Section::Authority,
                "example.org",
                types::SOA,
                3600,
                &soa,
            ),
        );
        assert_eq!(
            answering_zone(&above, "www.sub.example.org", "sub.example.org"),
            "sub.example.org"
        );
        // A referral from the root keeps the root's own name.
        assert_eq!(
            answering_zone(&above, "www.sub.example.org", "."),
            "example.org"
        );
    }

    fn walk(ds: bool) -> Vec<DelegationStep> {
        let mut root = DelegationStep::new(".", "a.root-servers.net", "198.41.0.4");
        root.next_zone = Some("org".into());
        root.ds_present = Some(true);
        let mut org = DelegationStep::new("org", "a0.org.afilias-nst.info", "199.19.56.1");
        org.next_zone = Some("example.org".into());
        org.ds_present = Some(ds);
        let zone = DelegationStep::new("example.org", "ns.example.org", "192.0.2.53");
        vec![root, org, zone]
    }

    #[test]
    fn a_dnskey_query_without_a_usable_answer_leaves_the_chain_unknown() {
        let steps = walk(true);
        let verdict = |keys, signed| dnssec_verdict(&steps, "example.org", keys, signed).0;
        assert_eq!(verdict(None, Some(true)), Dnssec::Unknown);
        assert_eq!(verdict(None, None), Dnssec::Unknown);
        assert_eq!(verdict(Some(true), None), Dnssec::Unknown);
        assert_eq!(verdict(Some(false), Some(true)), Dnssec::Broken);
        assert_eq!(verdict(Some(true), Some(false)), Dnssec::Broken);
        let (status, detail) = dnssec_verdict(&steps, "example.org", Some(true), Some(true));
        assert_eq!(status, Dnssec::Signed);
        assert!(detail.starts_with("org publishes a DS for example.org"));
        assert_eq!(
            dnssec_verdict(&steps, "example.org", None, Some(true)).1,
            "Couldn't ask example.org for its DNSKEY records, so the chain wasn't checked."
        );
        // A parent without a DS decides before any key is asked about.
        let (status, detail) = dnssec_verdict(&walk(false), "example.org", None, None);
        assert_eq!(status, Dnssec::Unsigned);
        assert_eq!(
            detail,
            "org publishes no DS for example.org, so the chain stops there."
        );
    }

    /// Offline stand-ins for what the zone's server sends back, built as wire messages and parsed.
    mod wire {
        use super::*;
        use crate::dns::client::ClientError;
        use crate::dns::message::Section;

        pub const AA: u16 = 0x8400;
        pub const NXDOMAIN: u16 = 3;
        pub const SERVFAIL: u16 = 2;
        pub const REFUSED: u16 = 5;

        pub fn soa(zone: &str) -> Vec<u8> {
            [
                name_data(&format!("ns.{zone}")),
                name_data(&format!("hostmaster.{zone}")),
                vec![0; 20],
            ]
            .concat()
        }

        /// An RRSIG over `covered`, signed by `zone`.
        pub fn rrsig(covered: u16, zone: &str) -> Vec<u8> {
            let mut rdata = covered.to_be_bytes().to_vec();
            rdata.extend_from_slice(&[13, 2, 0, 0, 0x0e, 0x10, 0x6a, 0, 0, 0, 0x69, 0, 0, 0, 0, 1]);
            rdata.extend(name_data(zone));
            rdata.extend_from_slice(&[1, 2, 3, 4]);
            rdata
        }

        pub fn dnskey() -> Vec<u8> {
            vec![1, 1, 3, 13, 1, 2, 3, 4]
        }

        pub fn ok(build: Builder) -> Result<Reply, ClientError> {
            Ok(Reply {
                response: reply(build),
                rtt: Duration::from_millis(5),
                over_tcp: false,
                size: 0,
            })
        }

        pub fn failed(question: &str, type_code: u16, rcode: u16) -> Result<Reply, ClientError> {
            ok(Builder::new(1, AA | rcode, question, type_code))
        }

        pub fn timeout() -> Result<Reply, ClientError> {
            Err(ClientError::Timeout("192.0.2.53".into()))
        }

        /// The zone's NOERROR answer for A, signed or not, with its keys or not.
        pub fn answer(name: &str, zone: &str, signed: bool) -> Result<Reply, ClientError> {
            let mut build = Builder::new(1, AA, name, types::A).record(
                Section::Answer,
                name,
                types::A,
                300,
                &[192, 0, 2, 10],
            );
            if signed {
                build = build.record(
                    Section::Answer,
                    name,
                    types::RRSIG,
                    300,
                    &rrsig(types::A, zone),
                );
            }
            ok(build)
        }

        /// NOERROR with no records of the type asked: the SOA in the authority section.
        pub fn nodata(
            name: &str,
            type_code: u16,
            zone: &str,
            signed: bool,
        ) -> Result<Reply, ClientError> {
            let mut build = Builder::new(1, AA, name, type_code).record(
                Section::Authority,
                zone,
                types::SOA,
                3600,
                &soa(zone),
            );
            if signed {
                build = build.record(
                    Section::Authority,
                    zone,
                    types::RRSIG,
                    3600,
                    &rrsig(types::SOA, zone),
                );
            }
            ok(build)
        }

        pub fn keys(zone: &str) -> Result<Reply, ClientError> {
            ok(Builder::new(1, AA, zone, types::DNSKEY)
                .record(Section::Answer, zone, types::DNSKEY, 3600, &dnskey())
                .record(
                    Section::Answer,
                    zone,
                    types::RRSIG,
                    3600,
                    &rrsig(types::DNSKEY, zone),
                ))
        }
    }

    /// What the walk does after its last referral, without the network: the zone from the reply
    /// to NS, then the keys and the answers as evidence, then the verdict.
    fn checked(
        name: &str,
        referred: &str,
        ns: Result<Reply, client::ClientError>,
        keys: Result<Reply, client::ClientError>,
        answers: Replies,
        ds: bool,
    ) -> (String, Dnssec, String) {
        let zone = answering_zone(&ns.unwrap().response, name, referred);
        let (status, detail) = dnssec_verdict(
            &walk(ds),
            &zone,
            key_evidence(keys),
            signature_evidence(&answers),
        );
        (zone, status, detail)
    }

    #[test]
    fn the_zone_s_replies_become_dnssec_evidence() {
        use wire::*;
        let signed = || vec![(types::A, answer("www.example.org", "example.org", true))];

        // A signed apex: NS in the answer names the zone.
        let apex = ok(Builder::new(1, AA, "example.org", types::NS).record(
            Section::Answer,
            "example.org",
            types::NS,
            3600,
            &name_data("ns.example.org"),
        ));
        let (zone, status, _) = checked(
            "example.org",
            "example.org",
            apex,
            keys("example.org"),
            vec![(types::A, answer("example.org", "example.org", true))],
            true,
        );
        assert_eq!((zone.as_str(), status), ("example.org", Dnssec::Signed));

        // A host below the signed apex: NODATA with the SOA names the zone, never the host.
        let host = || nodata("www.example.org", types::NS, "example.org", true);
        let (zone, status, _) = checked(
            "www.example.org",
            "org",
            host(),
            keys("example.org"),
            signed(),
            true,
        );
        assert_eq!((zone.as_str(), status), ("example.org", Dnssec::Signed));

        // A delegated child's alias, with the parent's SOA in the authority section.
        let alias = ok(Builder::new(1, AA, "www.sub.example.org", types::NS)
            .record(
                Section::Answer,
                "www.sub.example.org",
                types::CNAME,
                300,
                &name_data("edge.example.org"),
            )
            .record(
                Section::Authority,
                "example.org",
                types::SOA,
                3600,
                &soa("example.org"),
            ));
        let (zone, ..) = checked(
            "www.sub.example.org",
            "sub.example.org",
            alias,
            keys("sub.example.org"),
            signed(),
            true,
        );
        assert_eq!(zone, "sub.example.org");

        // No SOA and no NS: the zone the last referral named.
        let bare = ok(Builder::new(1, AA, "www.example.org", types::NS));
        let (zone, status, _) = checked(
            "www.example.org",
            "example.org",
            bare,
            keys("example.org"),
            signed(),
            true,
        );
        assert_eq!((zone.as_str(), status), ("example.org", Dnssec::Signed));

        // A parent without a DS.
        let (_, status, _) = checked(
            "www.example.org",
            "org",
            host(),
            keys("example.org"),
            signed(),
            false,
        );
        assert_eq!(status, Dnssec::Unsigned);

        // A DS, and the zone answers DNSKEY with NODATA.
        let (_, status, detail) = checked(
            "www.example.org",
            "org",
            host(),
            nodata("example.org", types::DNSKEY, "example.org", true),
            signed(),
            true,
        );
        assert_eq!(status, Dnssec::Broken);
        assert!(detail.contains("example.org serves no DNSKEY"));

        // Keys, and usable answers without signatures.
        let unsigned = vec![
            (types::A, answer("www.example.org", "example.org", false)),
            (
                types::AAAA,
                nodata("www.example.org", types::AAAA, "example.org", false),
            ),
        ];
        let (_, status, _) = checked(
            "www.example.org",
            "org",
            host(),
            keys("example.org"),
            unsigned,
            true,
        );
        assert_eq!(status, Dnssec::Broken);

        // The DNSKEY question without a usable answer.
        for outcome in [
            timeout(),
            failed("example.org", types::DNSKEY, SERVFAIL),
            failed("example.org", types::DNSKEY, REFUSED),
        ] {
            let (_, status, detail) =
                checked("www.example.org", "org", host(), outcome, signed(), true);
            assert_eq!(status, Dnssec::Unknown);
            assert_eq!(
                detail,
                "Couldn't ask example.org for its DNSKEY records, so the chain wasn't checked."
            );
        }

        // Every question for the name without a usable answer: nothing to read signatures from.
        let all = |outcome: fn(u16) -> Result<Reply, client::ClientError>| -> Replies {
            [types::A, types::AAAA, types::MX]
                .into_iter()
                .map(|type_code| (type_code, outcome(type_code)))
                .collect()
        };
        for answers in [
            all(|_| timeout()),
            all(|type_code| failed("www.example.org", type_code, SERVFAIL)),
            all(|type_code| failed("www.example.org", type_code, REFUSED)),
        ] {
            assert_eq!(signature_evidence(&answers), None);
            let (_, status, _) = checked(
                "www.example.org",
                "org",
                host(),
                keys("example.org"),
                answers,
                true,
            );
            assert_eq!(status, Dnssec::Unknown);
        }

        // Some questions fail, one signed answer stands.
        let partial = vec![
            (types::A, answer("www.example.org", "example.org", true)),
            (types::AAAA, timeout()),
            (types::MX, failed("www.example.org", types::MX, SERVFAIL)),
            (types::TXT, failed("www.example.org", types::TXT, REFUSED)),
        ];
        let (_, status, _) = checked(
            "www.example.org",
            "org",
            host(),
            keys("example.org"),
            partial,
            true,
        );
        assert_eq!(status, Dnssec::Signed);

        // Signed negative answers count as signatures: NXDOMAIN and NODATA with an RRSIG over the SOA.
        let mut negative = Builder::new(1, AA | NXDOMAIN, "nope.example.org", types::A).record(
            Section::Authority,
            "example.org",
            types::SOA,
            3600,
            &soa("example.org"),
        );
        negative = negative.record(
            Section::Authority,
            "example.org",
            types::RRSIG,
            3600,
            &rrsig(types::SOA, "example.org"),
        );
        assert_eq!(
            signature_evidence(&vec![(types::A, ok(negative))]),
            Some(true)
        );
        assert_eq!(
            signature_evidence(&vec![(
                types::A,
                nodata("www.example.org", types::A, "example.org", true)
            )]),
            Some(true)
        );
        assert_eq!(
            signature_evidence(&vec![(
                types::A,
                nodata("www.example.org", types::A, "example.org", false)
            )]),
            Some(false)
        );
    }

    #[test]
    fn an_unchecked_chain_says_why_in_the_report() {
        use crate::dns::result::tests::agreeing;
        use crate::model::{Outcome, Run, Tool};
        use crate::report::Report;
        use crate::FamilyChoice;

        let interpretation = |status: Dnssec, detail: &str| {
            let mut dns = agreeing();
            dns.dnssec = status;
            dns.dnssec_detail = detail.into();
            let mut run = Run::new(Tool::Dns, "example.com", FamilyChoice::Auto, 0, 0);
            run.dns = Some(dns);
            run.outcome = Some(Outcome::Reached);
            let json: serde_json::Value = serde_json::from_str(&Report::of(&run).json()).unwrap();
            json["interpretation"][0].as_str().unwrap().to_string()
        };

        // The walk's sentence for a DNSKEY question that got no usable answer.
        let (status, detail) =
            dnssec_verdict(&walk(true), "example.org", wire_key_timeout(), Some(true));
        assert_eq!(
            interpretation(status, &detail),
            "All sources agree. Resolves to 2 addresses, zone served by example-dns.net. DNSSEC unknown. Couldn't ask example.org for its DNSKEY records, so the chain wasn't checked."
        );
        // Without the walk's sentence, as in a run stored before it, nothing about DNSSEC.
        assert_eq!(
            interpretation(Dnssec::Unknown, ""),
            "All sources agree. Resolves to 2 addresses, zone served by example-dns.net."
        );
        // A signed chain reads as before.
        assert_eq!(
            interpretation(Dnssec::Signed, "org publishes a DS for example.org, the zone serves its DNSKEY records and its answers are signed."),
            "All sources agree. Resolves to 2 addresses, zone served by example-dns.net. DNSSEC records are present from the root down."
        );
    }

    fn wire_key_timeout() -> Option<bool> {
        key_evidence(wire::timeout())
    }

    #[test]
    fn names_are_asked_lower_case_without_dots_at_the_ends() {
        assert_eq!(normalize(" Example.COM. "), "example.com");
        assert_eq!(normalize("."), "");
    }

    #[test]
    fn resolv_conf_gives_each_resolver_once_without_its_interface() {
        let text = "# made by the system\nsearch lan\nnameserver 192.168.1.1\nnameserver fe80::1%en0\nnameserver 192.168.1.1\nnameserver nonsense\noptions ndots:1\n";
        let found = parse_resolv_conf(text);
        assert_eq!(
            found,
            vec![
                "192.168.1.1".parse::<IpAddr>().unwrap(),
                "fe80::1".parse().unwrap()
            ]
        );
        assert!(parse_resolv_conf("").is_empty());
    }

    #[test]
    fn the_defaults_are_the_apps() {
        let options = Options::default();
        let labels: Vec<&str> = options
            .public_resolvers
            .iter()
            .map(|resolver| resolver.label.as_str())
            .collect();
        assert_eq!(labels, ["Cloudflare", "Google", "Quad9"]);
        assert_eq!(options.types.len(), 9);
        assert_eq!(options.timeout, Duration::from_secs(3));
        assert_eq!(options.roots[0].0, "a.root-servers.net");
    }
}
