//! Priming (8 Dec 2026): NVIDIA's driver does a pipeline's one-time work
//! (35-55 µs for a small one on our test card, far more for the title's) at
//! its first `SetPipelineState` on any list. Measured on the card
//! (`primeprobe` in the probe tree): once a pipeline has been bound on any
//! list of any thread, even one closed and never executed whose allocator
//! is then reset, its later first bind on another list costs 0.1-0.2 µs,
//! and its first `ExecuteIndirect` is unchanged (0.1-0.5 µs). It is per
//! pipeline object: one re-created from its cached blob pays again.
//!
//! So each title pipeline is bound once, right after it is made, on a
//! throwaway list of the thread that made it (a `make` worker in play),
//! which is closed and its allocator reset after every bind: nothing stays
//! recorded against a pipeline the title may release. The list never
//! reaches a queue. The only state is a flag on the pipeline
//! (`HostPipeline::primed`) and the counters below, which the 5 s line
//! reports (`line`). `LARP_PSO_PRIME=0` turns it off.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Priming unless `LARP_PSO_PRIME=0`.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_PSO_PRIME").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, "pipelines: each made pipeline is bound once on its maker's throwaway list (driver first-use work off the recording threads)");
        on
    })
}

/// A thread's throwaway list: always open, never executed.
struct Primer {
    device: usize,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
}

impl Primer {
    fn new(device: &ID3D12Device) -> Option<Primer> {
        // SAFETY: plain creation of a direct allocator and an open list.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).ok()?;
            Some(Primer { device: device.as_raw() as usize, allocator, list })
        }
    }
}

thread_local! {
    static PRIMER: RefCell<Option<Primer>> = const { RefCell::new(None) };
}

/// Pipelines primed, and the microseconds their makers spent on it.
static PRIMED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
/// Pipelines not primed though asked (no throwaway list could be had).
static FAILED: AtomicU64 = AtomicU64::new(0);
/// A pipeline's first bind on a recording list: [count, microseconds] for
/// primed ones, then for unprimed ones.
static FIRST_BIND: [[AtomicU64; 2]; 2] = [[AtomicU64::new(0), AtomicU64::new(0)], [AtomicU64::new(0), AtomicU64::new(0)]];
/// A pipeline's first `ExecuteIndirect` on a recording list, the same way.
static FIRST_EXECUTE: [[AtomicU64; 2]; 2] = [[AtomicU64::new(0), AtomicU64::new(0)], [AtomicU64::new(0), AtomicU64::new(0)]];

/// Binds `pso` once on this thread's throwaway list, then closes it and
/// resets its allocator. True if it was bound.
pub(crate) fn prime(device: &ID3D12Device, pso: &ID3D12PipelineState) -> bool {
    if !on() {
        return false;
    }
    let t = Instant::now();
    let done = PRIMER.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|p| p.device != device.as_raw() as usize) {
            *slot = Primer::new(device);
        }
        let Some(p) = slot.as_ref() else { return false };
        // SAFETY: this thread's own open list; it is never executed, so its
        // allocator is reset at once and the list reopened on it.
        let reset = unsafe {
            p.list.SetPipelineState(pso);
            p.list.Close().and_then(|()| p.allocator.Reset()).and_then(|()| p.list.Reset(&p.allocator, None))
        };
        if reset.is_err() {
            *slot = None;
        }
        true
    });
    if done {
        PRIMED[0].fetch_add(1, Relaxed);
        PRIMED[1].fetch_add(t.elapsed().as_micros() as u64, Relaxed);
    } else {
        FAILED.fetch_add(1, Relaxed);
    }
    done
}

/// A pipeline's first bind on a recording list took `micros`.
pub(crate) fn first_bind(primed: bool, micros: u64) {
    let c = &FIRST_BIND[usize::from(!primed)];
    c[0].fetch_add(1, Relaxed);
    c[1].fetch_add(micros, Relaxed);
}

/// A pipeline's first `ExecuteIndirect` on a recording list took `micros`.
pub(crate) fn first_execute(primed: bool, micros: u64) {
    let c = &FIRST_EXECUTE[usize::from(!primed)];
    c[0].fetch_add(1, Relaxed);
    c[1].fetch_add(micros, Relaxed);
}

/// The 5 s line: what priming did since the last one.
pub(crate) fn line() {
    let take = |a: &AtomicU64| a.swap(0, Relaxed);
    let ms = |us: u64| us as f64 / 1e3;
    let primed = [take(&PRIMED[0]), take(&PRIMED[1])];
    let failed = take(&FAILED);
    let bind: [[u64; 2]; 2] = std::array::from_fn(|i| [take(&FIRST_BIND[i][0]), take(&FIRST_BIND[i][1])]);
    let exec: [[u64; 2]; 2] = std::array::from_fn(|i| [take(&FIRST_EXECUTE[i][0]), take(&FIRST_EXECUTE[i][1])]);
    if primed[0] + failed + bind[0][0] + bind[1][0] + exec[0][0] + exec[1][0] == 0 {
        return;
    }
    tracing::info!(
        "pipeline priming over 5 s: primed {} on their makers ({:.1} ms there), not primed {}; first binds on \
         recording lists: primed {} ({:.2} ms), unprimed {} ({:.2} ms); first indirect executions: primed {} ({:.2} \
         ms), unprimed {} ({:.2} ms)",
        primed[0],
        ms(primed[1]),
        failed,
        bind[0][0],
        ms(bind[0][1]),
        bind[1][0],
        ms(bind[1][1]),
        exec[0][0],
        ms(exec[0][1]),
        exec[1][0],
        ms(exec[1][1]),
    );
}
