//! Rules of Windows Firewall that concern this program.
//!
//! Between two programs on the same PC the firewall stays out of the way. It
//! matters for packets from an Xbox or another PC and for reflected ones.

use crate::reflect::REFLECT_IP;
use crate::sys::security;
use std::net::Ipv4Addr;
use std::path::Path;

const RULE_NAME: &str = "FH Gearbox telemetry";

/// Rules may be limited to a kind of network, private or public. Which one is
/// active is not looked up here, so an answer in our favour only counts if it
/// holds for both, and one against us counts for either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FirewallState {
    /// There is a rule against us, which beats any rule in our favour. Windows
    /// creates one when its question is closed or answered with "No".
    pub blocked: bool,
    /// Telemetry on this port is let in from the local network.
    pub allowed: bool,
    /// So are the packets that seem to come from [`REFLECT_IP`].
    pub allows_reflected: bool,
}

/// What the firewall thinks of this program listening on `port`. `None` if the
/// rules cannot be read.
pub fn firewall_state(port: u16) -> Option<FirewallState> {
    let rules = security::firewall_rules();
    let exe = std::env::current_exe().ok()?;
    (!rules.is_empty()).then(|| evaluate(&rules, &exe.to_string_lossy(), port))
}

/// Lets telemetry in. Needs administrator rights.
///
/// Removes all incoming rules for this very program first. Without that, an
/// earlier "No" would keep overriding the new rule.
pub(crate) fn allow_telemetry(port: u16) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let [remove, add] = commands(&exe, port);
    // Fails if there was nothing to remove.
    let _ = security::netsh(&remove);
    match security::netsh(&add) {
        Ok(true) => Ok(()),
        Ok(false) => Err("netsh did not accept the rule".into()),
        Err(error) => Err(error.to_string()),
    }
}

fn commands(exe: &Path, port: u16) -> [Vec<String>; 2] {
    let program = format!("program={}", exe.display());
    let command = |words: &[&str]| words.iter().map(|&w| w.to_owned()).collect::<Vec<_>>();
    let remove =
        command(&["advfirewall", "firewall", "delete", "rule", "name=all", "dir=in", &program]);
    let add = command(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        &format!("name={RULE_NAME}"),
        "dir=in",
        "action=allow",
        &program,
        "protocol=UDP",
        &format!("localport={port}"),
        // Many home networks are set to "public". The addresses are the limit:
        // the local network, and the one reflected packets seem to come from.
        "profile=any",
        &format!("remoteip=LocalSubnet,{REFLECT_IP}"),
        "enable=yes",
    ]);
    [remove, add]
}

/// Reads rules like `v2.31|Action=Allow|Active=TRUE|Dir=In|Protocol=17|LPort=80|App=…|`.
fn evaluate(rules: &[String], exe: &str, port: u16) -> FirewallState {
    let mut blocked = false;
    // Often one rule is for private networks and another one for public ones.
    let (mut local, mut reflected) = ([false; 2], [false; 2]);
    for rule in rules {
        let values = |key: &'static str| {
            rule.split('|').filter_map(move |field| {
                field.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v)
            })
        };
        let is =
            |key: &'static str, value: &str| values(key).any(|v| v.eq_ignore_ascii_case(value));
        if !is("Active", "TRUE") || !is("Dir", "In") || !is("App", exe) {
            continue;
        }
        // No protocol means all of them, no port likewise.
        if values("Protocol").next().is_some() && !is("Protocol", "17") {
            continue;
        }
        let mut ports = values("LPort").chain(values("LPort2_10")).peekable();
        if ports.peek().is_some() && !ports.any(|p| covers(p, port)) {
            continue;
        }
        blocked |= is("Action", "Block");
        if !is("Action", "Allow") {
            continue;
        }
        // The key ends in a version for words that came later.
        let ipv4 = || values("RA4").chain(values("RA42"));
        let any_sender =
            ["RA4", "RA42", "RA6", "RA62"].into_iter().all(|key| values(key).next().is_none());
        let from_local = any_sender || ipv4().any(|a| a.eq_ignore_ascii_case("LocalSubnet"));
        let from_reflect = any_sender || ipv4().any(|a| includes(a, REFLECT_IP));
        let any_network = values("Profile").next().is_none();
        for (i, network) in ["Private", "Public"].into_iter().enumerate() {
            let applies = any_network || is("Profile", network);
            local[i] |= applies && from_local;
            reflected[i] |= applies && from_reflect;
        }
    }
    FirewallState { blocked, allowed: local == [true; 2], allows_reflected: reflected == [true; 2] }
}

/// Whether `range` includes an address. It is written as `1.2.3.4`,
/// `1.2.3.4/24`, `1.2.3.4/255.255.255.0` or `1.2.3.4-1.2.3.9`.
fn includes(range: &str, address: Ipv4Addr) -> bool {
    let ip = |text: &str| text.parse::<Ipv4Addr>().ok().map(u32::from);
    let address = u32::from(address);
    if let Some((from, to)) = range.split_once('-') {
        return ip(from).is_some_and(|f| f <= address) && ip(to).is_some_and(|t| address <= t);
    }
    let (base, mask) = match range.split_once('/') {
        None => (range, Some(u32::MAX)),
        Some((base, mask)) => {
            let from_length = |n: u32| (n <= 32).then(|| u32::MAX.checked_shl(32 - n).unwrap_or(0));
            (base, ip(mask).or_else(|| mask.parse().ok().and_then(from_length)))
        }
    };
    ip(base).zip(mask).is_some_and(|(base, mask)| base & mask == address & mask)
}

fn covers(ports: &str, port: u16) -> bool {
    let (from, to) = ports.split_once('-').unwrap_or((ports, ports));
    match (from.parse::<u16>(), to.parse::<u16>()) {
        (Ok(from), Ok(to)) => (from..=to).contains(&port),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Games\FH Gearbox\fhrg.exe";

    fn state(rules: &[&str], port: u16) -> (bool, bool) {
        let rules: Vec<_> = rules.iter().map(|r| r.to_string()).collect();
        let FirewallState { blocked, allowed, .. } = evaluate(&rules, EXE, port);
        (blocked, allowed)
    }

    #[test]
    fn reads_stored_rules() {
        let allow = r"v2.31|Action=Allow|Active=TRUE|Dir=In|Protocol=17|LPort=8000|RA4=LocalSubnet|App=C:\Games\FH Gearbox\fhrg.exe|Name=FH Gearbox telemetry|";
        let block = r"v2.31|Action=Block|Active=TRUE|Dir=In|Protocol=17|Profile=Public|App=c:\games\fh gearbox\FHRG.exe|Name=fhrg.exe|";
        assert_eq!(state(&[], 8000), (false, false));
        assert_eq!(state(&[allow], 8000), (false, true));
        assert_eq!(state(&[allow], 8001), (false, false));
        assert_eq!(state(&[allow, block], 8000), (true, true));
        for harmless in [
            block.replace("Active=TRUE", "Active=FALSE"),
            block.replace("Dir=In", "Dir=Out"),
            block.replace("Protocol=17", "Protocol=6"),
            block.replace("FHRG", "other"),
            "rubbish||=|".into(),
        ] {
            assert_eq!(state(&[&harmless], 8000), (false, false), "{harmless}");
        }
        let range = allow.replace("LPort=8000", "LPort2_10=7000-9000");
        assert_eq!(state(&[&range], 8000), (false, true));
    }

    /// The rules Windows creates when the user answers its question.
    #[test]
    fn a_rule_for_one_kind_of_network_is_not_enough() {
        let rule = |profile: &str| {
            format!("v2.31|Action=Allow|Active=TRUE|Dir=In|Protocol=17|{profile}App={EXE}|")
        };
        let [private, public] = ["Profile=Private|", "Profile=Public|"].map(rule);
        assert_eq!(state(&[&private], 8000), (false, false));
        assert_eq!(state(&[&public], 8000), (false, false));
        assert_eq!(state(&[&private, &public], 8000), (false, true));
        assert_eq!(state(&[&rule("Profile=Private|Profile=Public|")], 8000), (false, true));
        assert_eq!(state(&[&rule("")], 8000), (false, true));
    }

    #[test]
    fn looks_at_who_may_send() {
        for (senders, allowed, allows_reflected) in [
            ("", true, true),
            ("RA4=LocalSubnet|RA6=LocalSubnet|", true, false),
            ("RA42=LocalSubnet|RA62=LocalSubnet|", true, false),
            ("RA4=192.0.2.1|RA4=LocalSubnet|", true, true),
            ("RA4=LocalSubnet|RA4=192.0.2.1/255.255.255.255|", true, true),
            ("RA4=192.168.1.20|", false, false),
            ("RA6=LocalSubnet|", false, false),
        ] {
            let rule = format!("v2.31|Action=Allow|Active=TRUE|Dir=In|{senders}App={EXE}|");
            let expected = FirewallState { blocked: false, allowed, allows_reflected };
            assert_eq!(evaluate(&[rule], EXE, 8000), expected, "{senders}");
        }
    }

    #[test]
    fn reads_every_notation_of_a_range() {
        for range in [
            "192.0.2.1",
            "192.0.2.0/24",
            "192.0.2.9/255.255.255.0",
            "192.0.0.0-192.0.2.1",
            "0.0.0.0/0",
        ] {
            assert!(includes(range, REFLECT_IP), "{range}");
        }
        for range in ["192.0.2.2", "192.0.3.0/24", "192.0.2.1/33", "192.0.2.2-192.0.2.9", "x", ""] {
            assert!(!includes(range, REFLECT_IP), "{range}");
        }
    }

    #[test]
    fn asks_for_as_little_as_possible() {
        let [remove, add] = commands(Path::new(EXE), 8000);
        let program = format!("program={EXE}");
        assert!(remove.contains(&program) && add.contains(&program));
        assert!(add.contains(&"localport=8000".into()));
        assert!(add.contains(&"remoteip=LocalSubnet,192.0.2.1".into()));
    }
}
