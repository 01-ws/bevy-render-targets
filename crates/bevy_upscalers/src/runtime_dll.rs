//! Where a vendor runtime DLL is looked for first: an environment variable.
//!
//! `BEVY_RENDER_TARGETS_FSR4_DLL` and `BEVY_RENDER_TARGETS_XESS_DLL` name the
//! file. The `CORTAO_*` names they replace came from this workspace's first
//! prototype, which was CORTAO (now one of its ambient-occlusion techniques).
//! The old names still work, with a warning, so a script that sets one does
//! not silently lose its runtime.

use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::{Mutex, OnceLock};

/// -> the value of `name`, else of `legacy` (warning once that it is renamed).
pub(crate) fn override_path(name: &str, legacy: &'static str) -> Option<OsString> {
    pick(std::env::var_os(name), std::env::var_os(legacy), name, legacy)
}

fn pick(
    current: Option<OsString>,
    old: Option<OsString>,
    name: &str,
    legacy: &'static str,
) -> Option<OsString> {
    if current.is_some() {
        return current;
    }
    let old = old?;
    // The first lookup is an early capability probe, made before Bevy's log
    // subscriber exists, so a log line alone is lost there: the notice goes
    // to stderr once, and to the log on every lookup (a few per run).
    static WARNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let first = WARNED
        .get_or_init(Default::default)
        .lock()
        .map(|mut warned| warned.insert(legacy))
        .unwrap_or(false);
    if first {
        eprintln!("warning: {legacy} is deprecated: set {name} instead");
    }
    bevy::log::warn!("{legacy} is deprecated: set {name} instead");
    Some(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_name_wins_and_the_old_one_still_works() {
        let new = Some(OsString::from("new.dll"));
        let old = Some(OsString::from("old.dll"));
        assert_eq!(pick(new.clone(), old.clone(), "NEW", "OLD_A"), new);
        assert_eq!(pick(None, old.clone(), "NEW", "OLD_B"), old);
        assert_eq!(pick(None, None, "NEW", "OLD_C"), None);
    }
}
