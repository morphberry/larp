//! Diagnostic log for work the layer drops silently (the screen hunt: the
//! indirect early returns, the dispatch with a graphics pipeline, the draw
//! drops the 5 s line rounded to nothing, the indirect group counts the
//! split cut). Lines only: nothing depends on anything here. Every line is
//! `info!` under [`TARGET`] (`larp_gpu::drops`). Called from paths that are
//! already rare (a drop); the per-frame cost is an atomic add.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// A token bucket: `rate` lines a second, a burst of as many.
pub(crate) struct Bucket {
    rate: f64,
    state: Mutex<(f64, Option<Instant>)>,
}

impl Bucket {
    pub(crate) const fn new(rate: f64) -> Bucket {
        Bucket { rate, state: Mutex::new((0.0, None)) }
    }

    /// Whether a line may be written now.
    pub(crate) fn allow(&self) -> bool {
        let now = Instant::now();
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (tokens, at) = *s;
        let tokens = match at {
            None => self.rate,
            Some(at) => (tokens + now.saturating_duration_since(at).as_secs_f64() * self.rate).min(self.rate),
        };
        if tokens >= 1.0 {
            *s = (tokens - 1.0, Some(now));
            true
        } else {
            *s = (tokens, Some(now));
            false
        }
    }
}

thread_local! {
    static REASON: Cell<&'static str> = const { Cell::new("") };
}

/// Why `State::execute_indirect` is about to return false (this thread).
pub(crate) fn reason(why: &'static str) {
    if !crate::diag::screens() {
        return;
    }
    REASON.with(|r| r.set(why));
}

fn take_reason() -> &'static str {
    REASON.with(|r| r.replace(""))
}

type By = (usize, u32, &'static str);
static INDIRECT_BY: Mutex<BTreeMap<By, u64>> = Mutex::new(BTreeMap::new());
static INDIRECT_SEEN: Mutex<BTreeSet<By>> = Mutex::new(BTreeSet::new());
static GRAPHICS: Mutex<BTreeMap<usize, u64>> = Mutex::new(BTreeMap::new());
static SAID: Bucket = Bucket::new(10.0);
static HELD_BACK: AtomicU64 = AtomicU64::new(0);

/// An indirect execution of `signature` (kind, stride, max records;
/// whether the arguments and the count were in a buffer) was dropped, for
/// the reason `execute_indirect` noted.
pub(crate) fn indirect(signature: usize, (kind, stride, max): (u32, u32, u32), (args_in_buffer, counted): (bool, bool)) {
    if !crate::diag::screens() {
        return;
    }
    let why = take_reason();
    let why = if why.is_empty() { "no reason noted (not reached, or masked)" } else { why };
    let key = (signature, kind, why);
    *INDIRECT_BY.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_insert(0) += 1;
    let fresh = INDIRECT_SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(key);
    if !fresh {
        return;
    }
    if !SAID.allow() {
        HELD_BACK.fetch_add(1, Relaxed);
        return;
    }
    tracing::info!(
        target: "larp_gpu::drops",
        signature = format_args!("{signature:#x}"),
        kind,
        stride,
        max,
        args_in_buffer,
        counted,
        frame = crate::frame::current(),
        "indirect execution dropped: {why} (said once per signature and reason)"
    );
}

/// A dispatch with a graphics pipeline was dropped.
pub(crate) fn graphics_dispatch(pipeline: usize) {
    if !crate::diag::screens() {
        return;
    }
    let mut g = GRAPHICS.lock().unwrap_or_else(|e| e.into_inner());
    let n = g.entry(pipeline).or_insert(0);
    *n += 1;
    let first = *n == 1;
    drop(g);
    if first {
        if SAID.allow() {
            tracing::info!(
                target: "larp_gpu::drops",
                pipeline = format_args!("{pipeline:#x}"),
                frame = crate::frame::current(),
                "dispatch dropped: a graphics pipeline is bound (said once per pipeline)"
            );
        } else {
            HELD_BACK.fetch_add(1, Relaxed);
        }
    }
}

/// Raw counts of the seconds since the last 5 s line: draws and dispatches
/// dropped without a host pipeline, indirect executions dropped.
static RAW: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Each second: the raw counts the headline averages.
pub(crate) fn second(draws_dropped: u64, indirect_dropped: u64) {
    if !crate::diag::screens() {
        return;
    }
    RAW[0].fetch_add(draws_dropped, Relaxed);
    RAW[1].fetch_add(indirect_dropped, Relaxed);
}

/// From a list's budget words as its run ended: the most groups in x one
/// split dispatch record asked, and the records that asked more than the
/// parts hold.
pub(crate) static SPLIT_ASKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The 5 s line: raw totals, the drops by signature and reason, and the
/// split clamp's largest group count and records over the parts.
pub(crate) fn report() {
    if !crate::diag::screens() {
        return;
    }
    let [draws, indirect] = [0, 1].map(|i| RAW[i].swap(0, Relaxed));
    let graphics: u64 = std::mem::take(&mut *GRAPHICS.lock().unwrap_or_else(|e| e.into_inner()))
        .values()
        .sum();
    let by = std::mem::take(&mut *INDIRECT_BY.lock().unwrap_or_else(|e| e.into_inner()));
    let largest = SPLIT_ASKED[0].swap(0, Relaxed);
    let over = SPLIT_ASKED[1].swap(0, Relaxed);
    let held = HELD_BACK.swap(0, Relaxed);
    let cap = u64::from(crate::indirect::SPLIT) * u64::from(crate::indirect::PART);
    let mut text = String::new();
    for ((signature, kind, why), n) in by.iter().take(12) {
        text.push_str(&format!("; {n} x kind {kind} sig {signature:#x}: {why}"));
    }
    if by.len() > 12 {
        text.push_str(&format!("; and {} more signature/reason pairs", by.len() - 12));
    }
    tracing::info!(
        target: "larp_gpu::drops",
        "5 s totals: draws and dispatches dropped without a host pipeline {draws}, indirect executions dropped {indirect}, \
         dispatches dropped with a graphics pipeline {graphics}; split clamp: largest group count asked {largest} \
         (the parts hold {cap}), {over} records over it; lines held back {held}{text}"
    );
}
