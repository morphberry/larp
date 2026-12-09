//! The title's film grain, the `F10` `film_grain` row: off, in cutscenes only (the default), or
//! on (the title's own). Live: each draw of one of the eight composite programs with grain
//! ([`has_grain`]) runs its grainless twin (`crate::pipeline::grainless_pipeline`,
//! translated with `larp_shader::emit::with_grain_left_out`) while [`left_out_now`]; the twin
//! differs from the program only in the grain's noise term, made 0 (the title's own result with a
//! grain strength of 0). While a twin is being made its draws keep the grain.
//!
//! In cutscenes only: what is a cutscene is the probe `larp-hle` sets ([`set_cutscene_probe`]:
//! the title's dominant camera director is none of its gameplay and cinematic-camera directors,
//! `larp_hle::vehicle::is_cutscene`), read once per frame. Without a probe (a build it does not
//! know) nothing is a cutscene: the grain is left out.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};

/// The row's values.
pub const OFF: u8 = 0;
pub const CUTSCENES: u8 = 1;
pub const ON: u8 = 2;

static MODE: AtomicU8 = AtomicU8::new(CUTSCENES);
static PROBE: OnceLock<fn() -> bool> = OnceLock::new();
/// The frame [`CUTSCENE`] was read for (`u64::MAX`: none yet).
static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
static CUTSCENE: AtomicBool = AtomicBool::new(false);

/// The eight composite programs with film grain, by the hash the layer names programs with
/// (`larp_shader::emit::by_hash` `NO_GRAIN` holds their code keys; `larp shader-info` on this
/// game build's containers gives both).
const GRAIN_PROGRAMS: [&str; 8] = [
    "21da915f3071c7a5", // PS_CompositeNoise
    "5970ee6dbc47ec61", // PS_CompositeNMBNoise
    "0d516ef9c316e80e", // PS_CompositeNoiseDM
    "edc1d860ca8cdb6f", // PS_CompositeNMBNoiseDM
    "be9c4e3519c1360a", // PS_CompositeMaskedLUTs
    "31d25b75128c30a0", // PS_CompositeNMBMaskedLUTs
    "7e423c68e6346a24", // PS_CompositeDMMaskedLUTs
    "7a5b7c591df68abf", // PS_CompositeNMBDMMaskedLUTs
];

/// Whether the program `hash` names has film grain the row can leave out.
pub(crate) fn has_grain(hash: &str) -> bool {
    GRAIN_PROGRAMS.contains(&hash)
}

/// Sets the row's value: [`OFF`], [`CUTSCENES`] or [`ON`] (another value: [`CUTSCENES`]).
pub fn ask(mode: u8) {
    MODE.store(if mode <= ON { mode } else { CUTSCENES }, Relaxed);
}

/// The row's value.
pub fn mode() -> u8 {
    MODE.load(Relaxed)
}

/// What tells a cutscene, once (`larp-hle`, at start, for a build it knows).
pub fn set_cutscene_probe(probe: fn() -> bool) {
    let _ = PROBE.set(probe);
}

/// Whether a cutscene is drawn in this frame (the probe, read at the frame's first ask).
pub fn cutscene() -> bool {
    let frame = crate::frame::current();
    if FRAME.swap(frame, Relaxed) != frame {
        let now = PROBE.get().is_some_and(|probe| probe());
        if CUTSCENE.swap(now, Relaxed) != now {
            tracing::info!(cutscene = now, "film grain: cutscene {}", if now { "began" } else { "ended" });
        }
    }
    CUTSCENE.load(Relaxed)
}

/// Whether draws of a program with grain run its grainless twin now.
pub fn left_out_now() -> bool {
    left_out(mode(), || cutscene())
}

fn left_out(mode: u8, cutscene: impl FnOnce() -> bool) -> bool {
    match mode {
        OFF => true,
        ON => false,
        _ => !cutscene(),
    }
}

/// The `F10` menu's line for the row.
pub fn status() -> String {
    let probe = if PROBE.get().is_some() { "" } else { " (no cutscene probe for this build: grain left out)" };
    let now = if left_out_now() { "left out now" } else { "kept now" };
    format!("film grain {now}{probe}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off: never; on: always the title's; in cutscenes only: kept exactly while a cutscene is drawn.
    #[test]
    fn grain_is_left_out_by_mode_and_cutscene() {
        assert!(left_out(OFF, || true));
        assert!(left_out(OFF, || false));
        assert!(!left_out(ON, || true));
        assert!(!left_out(ON, || false));
        assert!(!left_out(CUTSCENES, || true));
        assert!(left_out(CUTSCENES, || false));
    }
}
