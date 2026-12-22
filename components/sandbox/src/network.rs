//! A session's network: the internet and the local network, but nothing on this computer.
//!
//! pasta gives the sandbox an address equal to the host's own, so that one leads back into
//! the sandbox. The host has others, such as the ones of docker and libvirt, and pasta would
//! connect to those from outside. Routes don't stop that: a socket that is bound to the
//! interface goes round them. So a packet filter does.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};

/// Where the host can be reached when a session starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addresses {
    /// With their prefix length.
    v4: BTreeSet<String>,
    v6: BTreeSet<Ipv6Addr>,
}

impl Addresses {
    pub fn read() -> io::Result<Self> {
        let v4 = std::fs::read_to_string("/proc/net/fib_trie")?;
        let v6 = match std::fs::read_to_string("/proc/net/if_inet6") {
            // There is no IPv6.
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            other => other?,
        };
        let unclear = || io::Error::other("cannot tell which addresses this computer has");
        Self::parse(&v4, &v6).ok_or_else(unclear)
    }

    /// `None` if something can't be read, or there isn't even a loopback address.
    fn parse(fib_trie: &str, if_inet6: &str) -> Option<Self> {
        let mut found = Self::default();
        let mut address = None;
        for line in fib_trie.lines().map(str::trim) {
            if let Some(leaf) = line.strip_prefix("|-- ") {
                address = Some(leaf.parse::<Ipv4Addr>().ok()?);
            } else if line.ends_with(" host LOCAL") || line.ends_with(" link BROADCAST") {
                let prefix = line.split(' ').next()?;
                found.v4.insert(format!("{}{prefix}", address?));
            }
        }
        for line in if_inet6.lines() {
            let address = u128::from_str_radix(line.split(' ').next()?, 16).ok()?;
            found.v6.insert(address.into());
        }
        found.v4.contains("127.0.0.1/32").then_some(found)
    }

    /// The filter, for `nft`. It is in the sandbox's network, where the session can't
    /// change it. Broadcast and multicast come back to the host that sends them. A session
    /// with an ssh agent reaches port 22 only at the addresses of its hosts.
    pub fn filter(&self, ssh: Option<&[Ipv4Addr]>) -> String {
        const REFUSE: &str = "reject with icmpx admin-prohibited";
        let mut rules = String::new();
        let v4 = self.v4.iter().map(String::as_str);
        for address in v4.chain(["127.0.0.0/8", "224.0.0.0/4", "255.255.255.255"]) {
            let _ = writeln!(rules, "  ip daddr {address} {REFUSE}");
        }
        let v6 = self.v6.iter().map(ToString::to_string);
        for address in v6.chain(["::1".into(), "ff00::/8".into()]) {
            let _ = writeln!(rules, "  ip6 daddr {address} {REFUSE}");
        }
        if let Some(hosts) = ssh {
            let hosts: Vec<_> = hosts.iter().map(ToString::to_string).collect();
            let hosts = hosts.join(", ");
            let _ = writeln!(rules, "  ip daddr != {{ {hosts} }} tcp dport 22 {REFUSE}");
            let _ = writeln!(rules, "  meta nfproto ipv6 tcp dport 22 {REFUSE}");
        }
        format!(
            "table inet ludwig {{\n chain output {{\n  \
             type filter hook output priority 0; policy accept;\n  \
             oifname \"lo\" accept\n  \
             meta l4proto != {{ tcp, udp }} accept\n{rules} }}\n}}\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIB_TRIE: &str = "\
Main:
  +-- 0.0.0.0/0 3 0 4
     |-- 0.0.0.0
        /0 universe UNICAST
     +-- 127.0.0.0/8 2 0 2
        |-- 127.0.0.0
           /8 host LOCAL
        |-- 127.0.0.1
           /32 host LOCAL
     +-- 172.17.0.0/16 2 0 2
        |-- 172.17.0.0
           /16 link UNICAST
        |-- 172.17.0.1
           /32 host LOCAL
        |-- 172.17.255.255
           /32 link BROADCAST
Local:
        |-- 172.17.0.1
           /32 host LOCAL
";
    const IF_INET6: &str = "\
fe80000000000000331ea5712b9c1f6a 02 40 20 80   wlp4s0
00000000000000000000000000000001 01 80 10 80       lo
";

    #[test]
    fn every_address_of_the_host_is_refused_and_no_network_is() {
        let filter = Addresses::parse(FIB_TRIE, IF_INET6).unwrap().filter(None);
        let refused: Vec<_> = filter
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_suffix(" reject with icmpx admin-prohibited")
            })
            .collect();
        let expected = [
            "ip daddr 127.0.0.0/8",
            "ip daddr 127.0.0.1/32",
            "ip daddr 172.17.0.1/32",
            "ip daddr 172.17.255.255/32",
            "ip daddr 127.0.0.0/8",
            "ip daddr 224.0.0.0/4",
            "ip daddr 255.255.255.255",
            "ip6 daddr ::1",
            "ip6 daddr fe80::331e:a571:2b9c:1f6a",
            "ip6 daddr ::1",
            "ip6 daddr ff00::/8",
        ];
        assert_eq!(refused, expected);
    }

    #[test]
    fn with_an_ssh_agent_port_22_leads_only_to_its_hosts() {
        let addresses = Addresses::parse(FIB_TRIE, IF_INET6).unwrap();
        let hosts = [Ipv4Addr::new(192, 168, 1, 5), Ipv4Addr::new(10, 0, 0, 9)];
        let filter = addresses.filter(Some(&hosts));
        let without = addresses.filter(None);
        let added: Vec<_> = filter.lines().filter(|l| !without.contains(l)).collect();
        let refuse = "reject with icmpx admin-prohibited";
        assert_eq!(
            added,
            [
                format!("  ip daddr != {{ 192.168.1.5, 10.0.0.9 }} tcp dport 22 {refuse}"),
                format!("  meta nfproto ipv6 tcp dport 22 {refuse}"),
            ]
        );
        let last_host_rule = filter.rfind("ff00::/8").unwrap();
        assert!(
            filter.find("dport 22").unwrap() > last_host_rule,
            "the host stays closed"
        );
    }

    #[test]
    fn addresses_that_cannot_be_read_are_no_empty_list() {
        for (v4, v6) in [
            ("", ""),
            ("|-- x\n/32 host LOCAL", ""),
            (FIB_TRIE, "no address"),
        ] {
            assert_eq!(Addresses::parse(v4, v6), None, "{v4:?} {v6:?}");
        }
        assert!(Addresses::parse(FIB_TRIE, "").is_some(), "without IPv6");
        assert!(Addresses::read().is_ok());
    }
}
