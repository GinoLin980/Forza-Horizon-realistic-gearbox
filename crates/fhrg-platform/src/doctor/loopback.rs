//! The list of sandboxed apps that may talk to this PC.

use crate::game::Title;
use crate::sys::{Exemption, security};

/// Whether a package is exempt from loopback isolation. `None` if unknown.
pub fn loopback_status(family: &str) -> Option<bool> {
    let sid = security::container_sid(family)?;
    Some(security::exemptions()?.iter().any(|e| e.sid == sid))
}

/// Store packages of Horizon games installed for the current user.
pub fn installed_families() -> Vec<Title> {
    Title::ALL.into_iter().filter(|t| security::is_installed(t.package_family())).collect()
}

/// Adds an exemption. Needs administrator rights.
pub(super) fn allow(family: &str) -> Result<(), String> {
    let sid = security::container_sid(family).ok_or("the package has no identity")?;
    let old = security::exemptions().ok_or("the list of exemptions is not readable")?;
    let Some(new) = with_exemption(&old, sid) else { return Ok(()) };
    security::set_exemptions(&new).map_err(|code| format!("error {code}"))?;

    let now = security::exemptions().unwrap_or_default();
    let is_complete = new.iter().all(|e| now.iter().any(|n| n.sid == e.sid));
    is_complete.then_some(()).ok_or_else(|| "the exemption was not stored".into())
}

/// The list with one more entry, or `None` if it is there already.
///
/// Windows only offers to replace the whole list. Other programs rely on their
/// entries, so every one of them goes back in unchanged.
fn with_exemption(old: &[Exemption], sid: Vec<u32>) -> Option<Vec<Exemption>> {
    if old.iter().any(|e| e.sid == sid) {
        return None;
    }
    let mut new = old.to_vec();
    new.push(Exemption { sid, attributes: 0 });
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_exemptions_of_others() {
        let old = [
            Exemption { sid: vec![1, 2, 3], attributes: 4 },
            Exemption { sid: vec![1, 2, 9], attributes: 0 },
        ];
        let new = with_exemption(&old, vec![7]).unwrap();
        assert_eq!(new[..2], old);
        assert_eq!(new[2], Exemption { sid: vec![7], attributes: 0 });
        assert_eq!(with_exemption(&new, vec![7]), None);
        assert_eq!(with_exemption(&[], vec![7]).unwrap().len(), 1);
    }

    /// The identity is the hash of the name, so it is the same on every PC.
    #[cfg(windows)]
    #[test]
    fn derives_the_published_sid() {
        use libloading::os::windows::Library;
        // Wine ends the process when this function is called.
        let is_wine = Library::open_already_loaded("ntdll.dll")
            // SAFETY: only looks whether the name exists.
            .is_ok_and(|dll| unsafe { dll.get::<usize>(b"wine_get_version\0") }.is_ok());
        if is_wine {
            return;
        }
        let sid = security::container_sid(Title::Fh4.package_family()).unwrap();
        let tail = [
            4_229_748_693u32,
            3_326_341_846,
            1_495_081_741,
            1_528_692_508,
            1_131_203_849,
            336_638_721,
            4_261_848_658,
        ];
        assert_eq!(sid[3..], tail);
    }
}
