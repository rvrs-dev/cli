//! Responder changes: another address answering at a hop during an MTR. The rule is the one
//! `schema/README.md` writes down under Responders and responder changes, and
//! `schema/responder-changes.json` holds the CLI and the app to the same answers.
//!
//! A balancing router and a route change both make a responder change, and probes without a
//! fixed flow can't tell them apart, so rvrs states the change and never calls it a route change.

use std::collections::VecDeque;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Replies in a row that make an address the hop's responder.
pub const IN_A_ROW: u32 = 5;
/// How many of the hop's latest replies say whether it was balancing.
pub const RECENT: usize = 20;
/// The share of those an address needs for the hop not to be balancing, in percent.
pub const DOMINANT_PERCENT: usize = 70;
/// How many changes a hop keeps, the newest.
pub const KEPT: usize = 50;

/// Another address answering at a hop from `round` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// Counted from the run's first round, 1-based.
    pub round: u32,
    pub from: IpAddr,
    pub to: IpAddr,
}

/// What the rule knows of a hop after the replies it has read. A long MTR that drops its oldest
/// rounds keeps this for what it dropped, so a change keeps its round and isn't found twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Detector {
    /// The hop's responder, once an address answered 5 times in a row.
    #[serde(default)]
    responder: Option<IpAddr>,
    /// The run of replies being counted: the address, how many in a row, the round it began.
    #[serde(default)]
    streak: Option<(IpAddr, u32, u32)>,
    /// Whether the hop was balancing when that run began.
    #[serde(default)]
    streak_balancing: bool,
    /// The hop's latest replies, oldest first.
    #[serde(default)]
    recent: VecDeque<IpAddr>,
    #[serde(default)]
    changes: Vec<Change>,
    /// Replies per address over every reply read, in the order addresses first answered. A long
    /// MTR keeps these for the rounds it drops, so a hop's responders count the whole run, as the
    /// app counts them.
    #[serde(default)]
    counts: Vec<(IpAddr, u32)>,
}

impl Detector {
    /// Reads one reply. Replies come in round order, and a lost probe is no reply.
    pub fn reply(&mut self, round: u32, address: IpAddr) {
        let (count, began) = match self.streak {
            Some((last, count, began)) if last == address => (count + 1, began),
            _ => {
                // Judged on the replies before this run, so a real change isn't taken for
                // balancing by its own replies.
                self.streak_balancing = balancing(&self.recent);
                (1, round)
            }
        };
        self.streak = Some((address, count, began));
        match self.counts.iter_mut().find(|(seen, _)| *seen == address) {
            Some((_, replies)) => *replies += 1,
            None => self.counts.push((address, 1)),
        }
        self.recent.push_back(address);
        if self.recent.len() > RECENT {
            self.recent.pop_front();
        }
        if count < IN_A_ROW || self.responder == Some(address) {
            return;
        }
        let before = self.responder.replace(address);
        if let Some(before) = before {
            if !self.streak_balancing {
                self.changes.push(Change {
                    round: began,
                    from: before,
                    to: address,
                });
                if self.changes.len() > KEPT {
                    self.changes.remove(0);
                }
            }
        }
    }

    /// The changes found, oldest first.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Replies per address over every reply read, in the order addresses first answered.
    pub fn counts(&self) -> &[(IpAddr, u32)] {
        &self.counts
    }
}

/// Whether no address had 70% or more of these replies.
fn balancing(recent: &VecDeque<IpAddr>) -> bool {
    if recent.is_empty() {
        return false;
    }
    let most = recent
        .iter()
        .map(|address| recent.iter().filter(|other| *other == address).count())
        .max()
        .unwrap_or(0);
    most * 100 < recent.len() * DOMINANT_PERCENT
}

/// The sentence that states a hop's changes, the same on every surface.
pub fn sentence(ttl: u8, changes: &[Change]) -> Option<String> {
    let last = changes.last()?;
    Some(if changes.len() == 1 {
        format!(
            "Hop {ttl} changed responder at round {}, from {} to {}.",
            last.round, last.from, last.to
        )
    } else {
        format!(
            "Hop {ttl} changed responder {} times, last at round {}, from {} to {}.",
            changes.len(),
            last.round,
            last.from,
            last.to
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Cases {
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        replies: Vec<(Option<IpAddr>, u32)>,
        changes: Vec<Change>,
    }

    #[test]
    fn the_rule_finds_what_the_cases_say() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schema/responder-changes.json");
        let cases: Cases = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(cases.cases.len() >= 7);
        for case in cases.cases {
            let mut detector = Detector::default();
            let mut round = 0;
            for (address, count) in &case.replies {
                for _ in 0..*count {
                    round += 1;
                    if let Some(address) = address {
                        detector.reply(round, *address);
                    }
                }
            }
            assert_eq!(detector.changes(), case.changes.as_slice(), "{}", case.name);
        }
    }

    #[test]
    fn a_hop_keeps_its_newest_fifty_changes() {
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        let mut detector = Detector::default();
        let mut round = 0;
        for turn in 0..60 {
            for _ in 0..20 {
                round += 1;
                detector.reply(round, if turn % 2 == 0 { a } else { b });
            }
        }
        assert_eq!(detector.changes().len(), KEPT);
        assert_eq!(detector.changes().last().unwrap().round, 59 * 20 + 1);
    }

    #[test]
    fn the_sentence_states_the_change() {
        let change = |round, from: &str, to: &str| Change {
            round,
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        };
        assert_eq!(
            sentence(6, &[change(140, "198.51.100.1", "198.51.100.9")]).unwrap(),
            "Hop 6 changed responder at round 140, from 198.51.100.1 to 198.51.100.9."
        );
        assert_eq!(
            sentence(
                6,
                &[
                    change(41, "198.51.100.1", "198.51.100.9"),
                    change(90, "198.51.100.9", "198.51.100.1"),
                    change(140, "198.51.100.1", "198.51.100.9")
                ]
            )
            .unwrap(),
            "Hop 6 changed responder 3 times, last at round 140, from 198.51.100.1 to 198.51.100.9."
        );
        assert_eq!(sentence(6, &[]), None);
    }
}
