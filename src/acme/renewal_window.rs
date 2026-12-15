use std::collections::BTreeSet;
use std::time::SystemTime;

use crate::tls::CertInfo;

/// When the shared certificate must be renewed, and whether it covers this node's names.
pub struct RenewalWindow;

impl RenewalWindow {
    /// Due when there is no certificate, or less than a third of its lifetime is left.
    pub fn is_due(info: Option<&CertInfo>, now: SystemTime) -> bool {
        let Some(info) = info else {
            return true;
        };
        let Ok(left) = info.not_after.duration_since(now) else {
            return true;
        };
        let life = info
            .not_after
            .duration_since(info.not_before)
            .unwrap_or_default();
        left < life / 3
    }

    /// The certificate holds exactly `domains`, ignoring order and case.
    pub fn covers(info: &CertInfo, domains: &[String]) -> bool {
        let have: BTreeSet<String> = info.names.iter().map(|n| n.to_ascii_lowercase()).collect();
        let want: BTreeSet<String> = domains.iter().map(|n| n.to_ascii_lowercase()).collect();
        have == want
    }
}
