//! The address families a node can reach the internet over, as its heartbeat lists them
//! (`families` in `schema/node-protocol/README.md`).
//!
//! The API hands a schedule that names a family only to the nodes that list it, so a node
//! without IPv6 is never given a run it could only fail. The node itself skips nothing.
//!
//! Nothing here opens a socket. [`listed`] is handed the question it asks the system.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::Family;

/// A public address of each family. Nothing is sent to it: the system is asked which address a
/// packet toward it would leave from.
const TOWARD: [(Family, IpAddr); 2] = [
    (Family::V4, IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))),
    (
        Family::V6,
        IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
    ),
];

/// Whether packets that leave from this address reach the internet in the address's family.
///
/// An IPv4 address does unless it is unspecified, loopback or link-local: a node behind NAT
/// reaches the internet from a private address. An IPv6 address has no NAT to count on, so a
/// unique local one (fc00::/7) doesn't either.
pub fn reaches_internet(local: IpAddr) -> bool {
    match local {
        IpAddr::V4(v4) => !(v4.is_unspecified() || v4.is_loopback() || v4.is_link_local()),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            let link_local = first & 0xffc0 == 0xfe80;
            let unique_local = first & 0xfe00 == 0xfc00;
            // An IPv4 address written as IPv6 is an IPv4 route.
            let mapped = v6.to_ipv4_mapped().is_some();
            !(v6.is_unspecified() || v6.is_loopback() || link_local || unique_local || mapped)
        }
    }
}

/// The families a heartbeat lists, in the words a run's `family` option takes.
///
/// `source_toward` answers the address a packet toward a destination would leave from, and none
/// where the system has no route. `rvrs node` hands in [`crate::resolve::source_toward`], which
/// connects a UDP socket and sends nothing.
pub fn listed(source_toward: impl Fn(IpAddr) -> Option<IpAddr>) -> Vec<String> {
    TOWARD
        .iter()
        .filter(|(family, toward)| {
            source_toward(*toward)
                .is_some_and(|local| Family::of(local) == *family && reaches_internet(local))
        })
        .map(|(family, _)| family.label().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::address::Allowed;
    use crate::node::request::{check, Request};
    use crate::node::Limits;
    use crate::FamilyChoice;

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn ipv4_reaches_the_internet_from_any_address_a_nat_could_stand_behind() {
        for local in [
            "198.51.100.7",
            "10.0.0.12",
            "172.16.4.1",
            "192.168.1.20",
            // Shared address space, behind a provider's NAT.
            "100.64.3.9",
            // What a 464XLAT client translates from.
            "192.0.0.2",
        ] {
            assert!(reaches_internet(address(local)), "{local}");
        }
        for local in ["0.0.0.0", "127.0.0.1", "127.8.0.1", "169.254.10.3"] {
            assert!(!reaches_internet(address(local)), "{local}");
        }
    }

    #[test]
    fn ipv6_reaches_the_internet_from_a_global_address_only() {
        for local in ["2001:db8:4::12", "3fff:0:1::5"] {
            assert!(reaches_internet(address(local)), "{local}");
        }
        for local in [
            "::",
            "::1",
            "fe80::1c2b:3aff:fe4d:5e6f",
            "febf::1",
            // Unique local addresses, both halves of fc00::/7.
            "fd12:3456:789a::1",
            "fc00::1",
            // An IPv4 address in an IPv6 socket.
            "::ffff:198.51.100.7",
        ] {
            assert!(!reaches_internet(address(local)), "{local}");
        }
    }

    #[test]
    fn a_family_is_listed_when_its_route_leaves_from_an_address_that_counts() {
        let both = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("192.168.1.20")),
            IpAddr::V6(_) => Some(address("2001:db8:4::12")),
        });
        assert_eq!(both, ["IPv4", "IPv6"]);

        // A network that hands out unique local addresses and routes none of them out.
        let v4_only = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("10.0.0.12")),
            IpAddr::V6(_) => Some(address("fd12:3456:789a::1")),
        });
        assert_eq!(v4_only, ["IPv4"]);

        // No IPv6 route at all, which is what connect says on most lines without IPv6.
        let no_route = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("10.0.0.12")),
            IpAddr::V6(_) => None,
        });
        assert_eq!(no_route, ["IPv4"]);

        let v6_only = listed(|toward| match toward {
            IpAddr::V4(_) => None,
            IpAddr::V6(_) => Some(address("2001:db8:4::12")),
        });
        assert_eq!(v6_only, ["IPv6"]);

        assert!(listed(|_| None).is_empty());
        assert!(listed(|_| Some(address("127.0.0.1"))).is_empty());
    }

    #[test]
    fn an_address_of_the_other_family_lists_nothing() {
        // The answer for one family never counts for the other.
        let crossed = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("2001:db8:4::12")),
            IpAddr::V6(_) => Some(address("198.51.100.7")),
        });
        assert!(crossed.is_empty());
    }

    #[test]
    fn the_words_are_the_ones_a_runs_family_option_takes() {
        let words = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("198.51.100.7")),
            IpAddr::V6(_) => Some(address("2001:db8:4::12")),
        });
        let choices: Vec<FamilyChoice> = words
            .iter()
            .map(|word| {
                let request = Request {
                    run: "0e6d2f0a-8c0e-4f58-9a55-0b8f3f6f1c11".into(),
                    attempt: 1,
                    tool: "ping".into(),
                    target: "example.com".into(),
                    options: serde_json::json!({ "family": word })
                        .as_object()
                        .cloned()
                        .unwrap(),
                };
                check(&request, &["ping"], &Limits::default(), &Allowed::none())
                    .unwrap()
                    .family()
            })
            .collect();
        assert_eq!(choices, [FamilyChoice::V4, FamilyChoice::V6]);
    }

    #[test]
    fn the_heartbeats_example_lists_both() {
        let folder =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/node-protocol");
        let example: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(folder.join("fixtures/heartbeat.request.json")).unwrap(),
        )
        .unwrap();
        let both = listed(|toward| match toward {
            IpAddr::V4(_) => Some(address("198.51.100.7")),
            IpAddr::V6(_) => Some(address("2001:db8:4::12")),
        });
        assert_eq!(example["families"], serde_json::json!(both));
    }
}
