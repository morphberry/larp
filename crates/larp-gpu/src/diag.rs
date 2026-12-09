//! The one switch for the diagnostic logging added for the screen hunts
//! (`larp_gpu::standin` lines and 5 s summary, `larp_gpu::drops`,
//! `larp_gpu::memtags` and the d3dtags records behind it, the copy-back
//! confirm lines). `LARP_DIAG_SCREENS=1` turns them on; unset, nothing of
//! them runs: no thread, no text, no counters. Read once.

use std::sync::OnceLock;

/// Whether the screen diagnostics are on (`LARP_DIAG_SCREENS=1`).
#[inline]
pub(crate) fn screens() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_DIAG_SCREENS").is_ok_and(|v| v == "1"))
}

/// Whether the memtags/d3dtags records are kept: asked by the screen
/// diagnostics or by `LARP_DIAG_MEM=1` (whose site report names its ranges
/// with them). Off by default.
#[inline]
pub(crate) fn tags() -> bool {
    screens() || crate::memsites::on()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_screen_diagnostics_are_off_unless_asked() {
        // The tests run with the variable unset: nothing of the diagnostics runs.
        if std::env::var_os("LARP_DIAG_SCREENS").is_none() {
            assert!(!super::screens());
            if !crate::memsites::on() {
                assert!(!super::tags());
            }
        }
    }
}
