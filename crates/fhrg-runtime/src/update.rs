#[cfg(windows)]
const RELEASES: &str =
    "https://api.github.com/repos/GinoLin980/Forza-Horizon-realistic-gearbox/releases";

/// The newest release if it is newer than this program, `None` if it is not.
#[cfg(windows)]
pub(crate) fn newer_release() -> Result<Option<String>, ()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build(),
        )
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .user_agent("fhrg")
        .build()
        .into();
    let mut response = agent.get(RELEASES).call().map_err(|_| ())?;
    let text = response.body_mut().read_to_string().map_err(|_| ())?;
    newest(&text, crate::VERSION)
}

/// Releases are for Windows only.
#[cfg(not(windows))]
pub(crate) fn newer_release() -> Result<Option<String>, ()> {
    Err(())
}

/// Picks the tag of the newest release from GitHub's list, if it is newer than
/// the current version. Whoever tries a beta hears of the next one, others
/// only of finished versions.
#[cfg_attr(not(windows), allow(dead_code))]
fn newest(releases: &str, current: &str) -> Result<Option<String>, ()> {
    let releases: Vec<serde_json::Value> = serde_json::from_str(releases).map_err(|_| ())?;
    let current = parse(current).ok_or(())?;
    let is_offered = |r: &&serde_json::Value| {
        r["draft"] != true && (r["prerelease"] != true || !current.pre.is_empty())
    };
    let newest = releases
        .iter()
        .filter(is_offered)
        .filter_map(|r| r["tag_name"].as_str())
        .filter_map(|tag| Some((parse(tag)?, tag)))
        .max();
    Ok(newest.filter(|(version, _)| *version > current).map(|(_, tag)| tag.to_owned()))
}

/// As numbers, not text: 2.10 comes after 2.9. Old releases are tagged "v1.2",
/// which semver would reject.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse(tag: &str) -> Option<semver::Version> {
    let text = tag.trim().trim_start_matches(['v', 'V']);
    let dots = text.matches('.').count();
    let padded = if dots < 2 && !text.contains(['-', '+']) {
        format!("{text}{}", ".0".repeat(2 - dots))
    } else {
        text.to_owned()
    };
    semver::Version::parse(&padded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newest_of(tags: &[(&str, bool)], current: &str) -> Option<String> {
        let list: Vec<_> = tags
            .iter()
            .map(|(tag, pre)| serde_json::json!({"tag_name": tag, "prerelease": pre, "draft": false}))
            .collect();
        newest(&serde_json::to_string(&list).unwrap(), current).unwrap()
    }

    #[test]
    fn versions_are_numbers() {
        assert_eq!(newest_of(&[("v2.9", false), ("v2.10", false)], "2.9.0").unwrap(), "v2.10");
        assert_eq!(newest_of(&[("V3", false)], "2.9.0").unwrap(), "V3");
        assert_eq!(newest_of(&[("3.0.0", false)], "3.0.0"), None);
        assert_eq!(newest_of(&[("latest", false), ("v2.2.1", false)], "3.0.0-beta.1"), None);
    }

    #[test]
    fn betas_are_for_those_who_use_one() {
        let all = [("v3.0.0-beta.10", true), ("v3.0.0-beta.9", true), ("v2.2", false)];
        assert_eq!(newest_of(&all, "3.0.0-beta.1").unwrap(), "v3.0.0-beta.10");
        assert_eq!(newest_of(&all, "2.2.0"), None);
        assert_eq!(newest_of(&[("v3.0.0", false)], "3.0.0-beta.10").unwrap(), "v3.0.0");
    }

    #[test]
    fn drafts_and_errors_are_nothing() {
        let draft = r#"[{"tag_name": "v9.0.0", "draft": true, "prerelease": false}]"#;
        assert_eq!(newest(draft, "3.0.0"), Ok(None));
        assert_eq!(newest(r#"{"message": "rate limit"}"#, "3.0.0"), Err(()));
    }
}
