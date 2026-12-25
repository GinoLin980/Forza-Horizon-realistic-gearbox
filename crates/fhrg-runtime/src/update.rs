#[cfg(windows)]
const LATEST: &str =
    "https://api.github.com/repos/GinoLin980/Forza-Horizon-realistic-gearbox/releases/latest";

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
    let mut response = agent.get(LATEST).call().map_err(|_| ())?;
    let text = response.body_mut().read_to_string().map_err(|_| ())?;
    let release: serde_json::Value = serde_json::from_str(&text).map_err(|_| ())?;
    let tag = release["tag_name"].as_str().ok_or(())?;
    Ok(is_newer(tag, crate::VERSION).then(|| tag.to_owned()))
}

/// Releases are for Windows only.
#[cfg(not(windows))]
pub(crate) fn newer_release() -> Result<Option<String>, ()> {
    Err(())
}

/// Compares numbers, not text: 2.10 comes after 2.9. Old releases are tagged
/// "v1.2", which semver would reject.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_newer(tag: &str, current: &str) -> bool {
    let parse = |text: &str| {
        let text = text.trim().trim_start_matches(['v', 'V']);
        let dots = text.split(['-', '+']).next().unwrap_or(text).matches('.').count();
        let padded = if dots < 2 && !text.contains(['-', '+']) {
            format!("{text}{}", ".0".repeat(2 - dots))
        } else {
            text.to_owned()
        };
        semver::Version::parse(&padded).ok()
    };
    parse(tag).zip(parse(current)).is_some_and(|(a, b)| a > b)
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn versions_are_numbers() {
        assert!(is_newer("v2.10", "2.9.0"));
        assert!(is_newer("V3", "2.9.0"));
        assert!(is_newer("3.0.0", "3.0.0-beta.1"));
        assert!(!is_newer("v2.2.1", "3.0.0-beta.1"));
        assert!(!is_newer("3.0.0", "3.0.0"));
        assert!(!is_newer("latest", "3.0.0"));
    }
}
