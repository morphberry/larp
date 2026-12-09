//! The title's write-combined heap, committed as it is used.
//!
//! The title commits the whole heap at start (`xmem_init_memtype_heaps`,
//! the console's size for it) and its allocator hands out ranges of it;
//! an allocation that finds no room stops the title at a break. The
//! allocator keeps its books beside the heap, not in it, and takes and
//! frees through two entries of its class (`xmem_extheap_alloc_vfn`,
//! `xmem_extheap_free_vfn`).
//! Nothing of the title's needs a byte of the heap
//! outside a live allocation, and none relies on an allocation's memory
//! being cleared.
//!
//! So the heap is only reserved here ([`on_demand`], asked by
//! `XMemVirtualAlloc`), at a size no quality option reaches, and the two
//! entries are detoured: an allocation's pages are committed when the
//! allocator hands it out ([`allocated`]), and when it is freed the pages
//! no neighbour shares are given back ([`freeing`]). The process then
//! holds what the title has allocated, not the console's worst case.
//!
//! The pages are given back before the allocator hears of the free: until
//! then no other allocation can be handed their range, and one handed a
//! neighbouring range meanwhile commits its own pages again before its
//! caller has the address.
//!
//! On the console a freed range stays readable. A read or write of the
//! heap outside a live allocation (the title's after a free, or one of
//! ours of a buffer just released) faults here; the handler commits the
//! page and has the instruction run again, and the count is in the memory
//! line ([`figures`]).
//!
//! **Commit at first touch** (on by default, each off with its switch
//! `=0`, read once):
//! - `LARP_MEM_WC_TOUCH`: the heap's allocations are not committed when
//!   handed out either. The first access of a page of a live allocation
//!   faults here and the handler commits the [`CHUNK`] around it within
//!   the allocation (all of it when it is smaller), so a fault is rare and
//!   a page no one touches is never committed (a test run: 1.13 GB of the heap's
//!   1.5 GB committed was never resident).
//! - `LARP_MEM_XMEM_TOUCH`: the title's big heaps that `XMemVirtualAlloc`
//!   reserves and commits in one call (`larp_hle` xmem, [`touch_reserved`])
//!   are only reserved; the same handler commits a [`CHUNK`] of one at its
//!   first touch. A fresh commit reads zero, as the title's commit did.
//!
//! Nothing is tracked per page or per touch: the decision is the
//! reservation's (or the allocation's, with the live allocations' map the
//! heap already keeps). The kernel does not fault: a copy of ours through
//! it into or out of a page not touched yet fails, and its caller commits
//! the range ([`commit_for_kernel`]) and copies again, on that failure
//! path only; and memory that will be committed at its first touch is the
//! title's for the layer's question whether memory is there
//! ([`committed_on_touch`]).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, PAGE_READWRITE, VirtualAlloc, VirtualFree};

/// The host's page.
const PAGE: usize = 4096;

/// What a first touch commits at most: the 2 MiB block that holds the
/// touched page, moved to lie inside the allocation or reservation
/// ([`chunk_around`]); one smaller than that is committed whole.
pub const CHUNK: usize = 2 << 20;

/// `LARP_MEM_WC_TOUCH` (on unless `=0`), read at [`reserved`]: the heap's
/// allocations are committed at their first touch, not when handed out.
static WC_TOUCH: AtomicBool = AtomicBool::new(false);

/// Whether a switch's value turns it on: `1` only.
pub fn switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether a switch that is on by default stays on: unset or anything but
/// `0` (the `LARP_MEM_*` memory fixes).
pub fn default_on(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// `LARP_MEM_XMEM_TOUCH` (on unless `=0`): the title's big committed heaps
/// are committed at their first touch ([`touch_reserved`]). Read once.
pub fn xmem_touch() -> bool {
    static ON: AtomicU8 = AtomicU8::new(0);
    match ON.load(Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = default_on(std::env::var("LARP_MEM_XMEM_TOUCH").ok().as_deref());
            ON.store(if on { 2 } else { 1 }, Relaxed);
            if on {
                tracing::info!(
                    chunk_mb = CHUNK >> 20,
                    "xmem (LARP_MEM_XMEM_TOUCH): the title's big committed heaps are committed at their first touch"
                );
            }
            on
        }
    }
}

/// The title's reservations committed at their first touch
/// ([`touch_reserved`]), for the run.
static TOUCH: crate::regions::RangeSet<8> = crate::regions::RangeSet::new();

/// First-touch commits and their bytes since the start: the heap's, then
/// the reservations' (for the memory lines' gauges).
static TOUCHED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The window a first touch of the page at `at` commits: the
/// `chunk`-aligned block that holds it, moved or cut to lie within
/// `[lo, hi)`, `chunk` long, or all of `[lo, hi)` when that is shorter.
/// `lo <= at < hi`; all page-aligned, `chunk` a power of two.
pub fn chunk_around(at: usize, lo: usize, hi: usize, chunk: usize) -> (usize, usize) {
    debug_assert!(lo <= at && at < hi && chunk.is_power_of_two());
    let want = chunk.min(hi - lo);
    let from = (at & !(chunk - 1)).max(lo);
    let to = from.saturating_add(want).min(hi);
    // Cut at `hi`: moved down to keep its length.
    (to.saturating_sub(want).max(lo).min(from), to)
}

/// The title's allocator object for the heap, 0 until [`arm`].
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
/// The heap's reservation and the protection its pages are committed with,
/// zeros until [`reserved`].
static RANGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PROTECT: AtomicUsize = AtomicUsize::new(0);
/// Live allocations by address: their lengths.
static LIVE: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());
/// Bytes committed now and at most, pages committed by the handler, and
/// commits the host refused; then, since [`figures`] last took them, the
/// commits of [`allocated`], nanoseconds in them, the decommits of
/// [`freeing`] and nanoseconds in them (each under the live allocations'
/// lock, in every build).
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const COMMITS: usize = 4;
const COMMIT_NS: usize = 5;
const DECOMMITS: usize = 6;
const DECOMMIT_NS: usize = 7;
/// Frames presented when [`figures`] last took the per-frame counts.
static FIGURES_FRAME: AtomicU64 = AtomicU64::new(0);

/// The detours on the allocator's entries are in place for the allocator
/// object at `allocator`: from now on the heap's reservation is not
/// committed. Call before the title runs.
pub fn arm(allocator: usize) {
    ALLOCATOR.store(allocator, Relaxed);
}

/// Whether a reservation with these arguments of `XMemVirtualAlloc` is the
/// heap's and is to be made without its commit.
pub fn on_demand(kind: u32, flags: u64, protect: u32) -> bool {
    ALLOCATOR.load(Relaxed) != 0 && crate::regions::is_wc_heap(kind, flags, protect)
}

/// The heap was reserved at `[base, base + len)`, its pages to be
/// committed with the host protection `protect`.
pub fn reserved(base: usize, len: usize, protect: u32) {
    let touch = default_on(std::env::var("LARP_MEM_WC_TOUCH").ok().as_deref());
    reserved_as(base, len, protect, touch);
    if touch {
        tracing::info!(
            chunk_mb = CHUNK >> 20,
            "write-combined heap (LARP_MEM_WC_TOUCH): allocations are committed at their first touch, not when handed out"
        );
    }
}

/// [`reserved`] with the switch's answer given.
fn reserved_as(base: usize, len: usize, protect: u32, touch: bool) {
    WC_TOUCH.store(touch, Relaxed);
    PROTECT.store(protect as usize, Relaxed);
    RANGE[1].store(base + len, Relaxed);
    RANGE[0].store(base, Relaxed);
    install();
}

/// The title's reservation `[base, base + len)`, which its call asked to
/// commit, was made reserved only (`LARP_MEM_XMEM_TOUCH`, decided by
/// `larp_hle`'s `XMemVirtualAlloc` once, for the reservation): its pages
/// are committed read-write at their first touch, a [`CHUNK`] at a time.
pub fn touch_reserved(base: usize, len: usize) {
    if len == 0 {
        return;
    }
    TOUCH.add(base, len.next_multiple_of(PAGE));
    install();
}

/// Whether all of `[at, at + len)` is memory committed at its first touch
/// and not yet touched as far as a question of the layer goes: one of the
/// title's reservations of [`touch_reserved`], or inside one live
/// allocation of the heap with `LARP_MEM_WC_TOUCH`. Asked by
/// `crate::texture::committed` only for pages the kernel says are not
/// there.
pub fn committed_on_touch(at: usize, len: usize) -> bool {
    if TOUCH.contains(at, len) {
        return true;
    }
    if !WC_TOUCH.load(Relaxed) || !in_range(at) {
        return false;
    }
    let live = live();
    live.range(..=at).next_back().is_some_and(|(&a, &n)| at.saturating_add(len.max(1)) <= a + n)
}

/// Before the kernel copies into or out of `[at, at + len)` again, after a
/// copy that failed: commits what of it is memory committed at its first
/// touch (of the heap, only inside live allocations). True if any of it is
/// such memory and was committed, so that the caller tries once more.
/// Called on the failure path of a kernel copy only.
pub(crate) fn commit_for_kernel(at: usize, len: usize) -> bool {
    if len == 0 {
        return false;
    }
    let end = at.saturating_add(len);
    let mut done = false;
    // The title's reservations: the one `at` lies in, and the one the end
    // lies in (a copy over two reservations).
    let mut seen = None;
    for probe in [at, end - 1] {
        let found = TOUCH.find(probe);
        if found == seen {
            continue;
        }
        seen = found;
        if let Some((base, top)) = found {
            let from = at.max(base) & !(PAGE - 1);
            let to = end.min(top).next_multiple_of(PAGE);
            // SAFETY: pages of a reservation of the title's made reserved
            // for first-touch commits; committing a committed page leaves
            // it as it is.
            if from < to && unsafe { !VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PAGE_READWRITE).is_null() } {
                count_touch(2, to - from);
                done = true;
            }
        }
    }
    let (heap, heap_end) = (RANGE[0].load(Relaxed), RANGE[1].load(Relaxed));
    if WC_TOUCH.load(Relaxed) && heap != 0 && at < heap_end && heap < end {
        let live = live();
        let first = live.range(..at).next_back().filter(|&(&a, &n)| a + n > at).map_or(at, |(&a, _)| a);
        for (&a, &n) in live.range(first..end) {
            let from = a.max(at) & !(PAGE - 1);
            let to = (a + n).min(end).next_multiple_of(PAGE);
            // SAFETY: pages of a live allocation of the heap's reservation,
            // under the live allocations' lock as the frees' decommits are.
            if from < to
                && unsafe { !VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PROTECT.load(Relaxed) as u32).is_null() }
            {
                count_touch(0, to - from);
                done = true;
            }
        }
    }
    done
}

/// Counts a first-touch commit of `bytes`: `at` 0 the heap's, 2 a
/// reservation's.
fn count_touch(at: usize, bytes: usize) {
    TOUCHED[at].fetch_add(1, Relaxed);
    TOUCHED[at + 1].fetch_add(bytes as u64, Relaxed);
}

fn in_range(at: usize) -> bool {
    let base = RANGE[0].load(Relaxed);
    base != 0 && base <= at && at < RANGE[1].load(Relaxed)
}

fn live() -> std::sync::MutexGuard<'static, BTreeMap<usize, usize>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages
/// are committed before the caller has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let len = len.max(1);
    let (from, to) = (at & !(PAGE - 1), (at + len).next_multiple_of(PAGE));
    let mut live = live();
    live.insert(at, len);
    if WC_TOUCH.load(Relaxed) {
        // Committed at its first touch (module comment); counted as handed
        // out.
        let now = COUNTS[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
        COUNTS[1].fetch_max(now, Relaxed);
        return;
    }
    let started = std::time::Instant::now();
    // SAFETY: pages of the heap's reservation; committing a committed page
    // leaves it as it is.
    let done = unsafe { VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PROTECT.load(Relaxed) as u32) };
    COUNTS[COMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    COUNTS[COMMITS].fetch_add(1, Relaxed);
    if done.is_null() {
        let error = std::io::Error::last_os_error();
        COUNTS[3].fetch_add(1, Relaxed);
        tracing::error!(at = format_args!("{at:#x}"), len, %error, "write-combined heap: an allocation's pages could not be committed");
        return;
    }
    let now = COUNTS[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
    COUNTS[1].fetch_max(now, Relaxed);
}

/// The allocator object `allocator` is about to free the allocation at
/// `at`: the pages no live neighbour shares are given back.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let mut live = live();
    let Some(len) = live.remove(&at) else {
        return;
    };
    let below = live.range(..at).next_back().map_or(0, |(&a, &n)| a + n);
    let above = live.range(at..).next().map_or(usize::MAX, |(&a, _)| a);
    let from = (at & !(PAGE - 1)).max(below.next_multiple_of(PAGE));
    let to = (at + len).next_multiple_of(PAGE).min(above & !(PAGE - 1));
    // What the commit counted and this does not give back stays counted
    // with the neighbours that share it: the figure is pages, not bytes
    // asked for, and a page two allocations share was counted by each.
    COUNTS[0].fetch_sub(((at + len).next_multiple_of(PAGE) - (at & !(PAGE - 1))) as u64, Relaxed);
    if from < to {
        let started = std::time::Instant::now();
        // SAFETY: whole pages of the heap's reservation that no live
        // allocation reaches; the allocator has not freed the range yet,
        // so none is handed it meanwhile.
        unsafe { VirtualFree(from as *mut _, to - from, MEM_DECOMMIT) };
        COUNTS[DECOMMIT_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
        COUNTS[DECOMMITS].fetch_add(1, Relaxed);
    }
}

/// Bytes of the heap committed for live allocations now and at most (a
/// page two allocations share counted for each; with `LARP_MEM_WC_TOUCH`
/// handed out, as their commit waits for their first touch), pages the handler
/// committed for an access outside a live allocation, and commits the host
/// refused; then per frame since the last call, commits, milliseconds in
/// them, decommits and milliseconds in them. `None` while the heap is the
/// title's own commit.
pub(crate) fn figures() -> Option<([u64; 4], [f64; 4])> {
    if RANGE[0].load(Relaxed) == 0 {
        return None;
    }
    let now = crate::queue::presented();
    let frames = now.saturating_sub(FIGURES_FRAME.swap(now, Relaxed)).max(1) as f64;
    let per_frame = [COMMITS, COMMIT_NS, DECOMMITS, DECOMMIT_NS].map(|i| {
        let n = COUNTS[i].swap(0, Relaxed) as f64 / frames;
        if i == COMMIT_NS || i == DECOMMIT_NS { n / 1e6 } else { n }
    });
    Some((std::array::from_fn(|i| COUNTS[i].load(Relaxed)), per_frame))
}

/// An access violation of `what` (0 read, 1 write) at `at`: true if it was
/// in the heap or in a reservation committed at its first touch and its
/// memory is committed now, so the instruction may run again. The
/// layer's own handlers registered after this module's (`crate::watch`,
/// `crate::safecopy`), which Windows calls first, ask this before
/// anything else, so the order they were installed in does not matter.
///
/// With both switches off it takes nothing: the other handlers then see
/// every fault as before, and this module's own handler serves the heap
/// as before.
pub(crate) fn take_fault(what: usize, at: usize) -> bool {
    if what > 1 {
        return false;
    }
    if in_range(at) {
        return WC_TOUCH.load(Relaxed) && heap_fault(what, at, 0);
    }
    TOUCH.find(at).is_some_and(|range| reservation_fault(at, range))
}

/// [`take_fault`] in the heap; `code` the faulting instruction (0 when
/// not known), for the warning.
fn heap_fault(what: usize, at: usize, code: usize) -> bool {
    let page = at & !(PAGE - 1);
    if WC_TOUCH.load(Relaxed) {
        // Under the live allocations' lock, as their frees' decommits:
        // the allocation found stays live until its window is committed.
        let live = live();
        if let Some((a, n)) = live.range(..=at).next_back().filter(|&(&a, &n)| at < a + n).map(|(&a, &n)| (a, n)) {
            let (from, to) = chunk_around(page, a & !(PAGE - 1), (a + n).next_multiple_of(PAGE), CHUNK);
            // SAFETY: pages of a live allocation of the heap's reservation.
            if unsafe { VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PROTECT.load(Relaxed) as u32) }.is_null() {
                return false;
            }
            count_touch(0, to - from);
            return true;
        }
    }
    // SAFETY: a page of the heap's reservation. No lock is taken: a
    // free giving the same page back at this moment leaves it to fault
    // once more.
    if unsafe { VirtualAlloc(page as *const _, PAGE, MEM_COMMIT, PROTECT.load(Relaxed) as u32) }.is_null() {
        return false;
    }
    if COUNTS[2].fetch_add(1, Relaxed) < 8 {
        tracing::warn!(
            at = format_args!("{at:#x}"),
            code = format_args!("{code:#x}"),
            write = what == 1,
            "write-combined heap: an access outside a live allocation, its page committed"
        );
    }
    true
}

/// [`take_fault`] in the reservation `(base, end)`: only a page that is
/// reserved and still the reservation's (not released and the range
/// taken by another allocation since) is committed, with the
/// [`CHUNK`] around it. One found committed read-write was committed by
/// another thread's fault meanwhile: the instruction runs again. Any other
/// committed page that faults is not this handler's.
fn reservation_fault(at: usize, (base, end): (usize, usize)) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_PRIVATE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let page = at & !(PAGE - 1);
    // SAFETY: plain data, filled by the query of our own address space.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    let known = unsafe { VirtualQuery(page as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
    if !known || info.Type != MEM_PRIVATE || info.AllocationBase as usize != base {
        return false;
    }
    if info.State == MEM_COMMIT {
        return info.Protect == PAGE_READWRITE;
    }
    if info.State != MEM_RESERVE {
        return false;
    }
    let (from, to) = chunk_around(page, base, end, CHUNK);
    // SAFETY: pages of a reservation of the title's made reserved for
    // first-touch commits; a committed page among them stays as it is.
    if unsafe { VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
        return false;
    }
    count_touch(2, to - from);
    true
}

/// Installs the handler for an access of the heap outside a live
/// allocation, and of memory committed at its first touch, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        let taken = if in_range(at) {
            what <= 1 && heap_fault(what, at, r.ExceptionAddress as usize)
        } else {
            take_fault(what, at)
        };
        if taken { EXCEPTION_CONTINUE_EXECUTION } else { EXCEPTION_CONTINUE_SEARCH }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits
    // memory of ours.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(outside));
        crate::memtags::register_gauge("wc-heap first-touch commits, cumulative (wcdemand)", || {
            TOUCHED[1].load(Relaxed)
        });
        crate::memtags::register_gauge("xmem first-touch commits, cumulative (wcdemand)", || TOUCHED[3].load(Relaxed));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualQuery};

    const MIB: usize = 1 << 20;

    /// The state of the page at `at`, and the run of pages in that state
    /// from the region's start: `(state, region start, region length)`.
    fn state(at: usize) -> (u32, usize, usize) {
        // SAFETY: plain data, filled by the query of our own address space.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        assert_ne!(unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) }, 0);
        (info.State, info.BaseAddress as usize, info.RegionSize)
    }

    /// A reservation of `len` bytes, never released: a test's range stays
    /// one of first-touch commits for the process, so its addresses must
    /// not be another test's later.
    fn reserve(len: usize) -> usize {
        // SAFETY: a fresh reservation of our own.
        let at = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        at
    }

    /// The window is `chunk` long (or the whole range when shorter), holds
    /// the touched page, lies inside the range, and is the aligned block
    /// where the range allows.
    #[test]
    fn a_first_touch_window_is_the_chunk_inside_the_range() {
        const C: usize = 2 * MIB;
        let page = 4096;
        // Inside: the aligned block.
        assert_eq!(chunk_around(0x10_0030_0000, 0x10_0000_0000, 0x10_1000_0000, C), (0x10_0020_0000, 0x10_0040_0000));
        // At the start of a range that begins inside a block: moved up, still a chunk.
        assert_eq!(chunk_around(0x10_0001_0000, 0x10_0001_0000, 0x10_1000_0000, C), (0x10_0001_0000, 0x10_0021_0000));
        // At the end of a range that ends inside a block: moved down to keep its length.
        assert_eq!(chunk_around(0x10_0FF0_0000, 0x10_0000_0000, 0x10_0FF0_1000, C), (0x10_0FD0_1000, 0x10_0FF0_1000));
        // A range smaller than a chunk: all of it.
        assert_eq!(chunk_around(0x10_001F_F000, 0x10_001F_E000, 0x10_0020_2000, C), (0x10_001F_E000, 0x10_0020_2000));
        // Every page of an odd range: inside, holding the page, `min(chunk, range)` long.
        let (lo, hi) = (0x20_0003_0000usize, 0x20_0003_0000usize + 5 * MIB + 3 * page);
        let mut at = lo;
        while at < hi {
            let (from, to) = chunk_around(at, lo, hi, C);
            assert!(lo <= from && from <= at && at < to && to <= hi, "{at:#x}: {from:#x}..{to:#x}");
            assert_eq!(to - from, C);
            at += page;
        }
    }

    /// A reservation of the title's committed at its first touch: nothing is
    /// committed before; the first read commits the chunk around it, which
    /// reads zero; the pages beside it stay reserved; the layer's question
    /// says the memory is there before the touch; a kernel copy that failed
    /// commits its range for the retry.
    #[test]
    fn a_first_touch_commits_its_chunk_of_a_title_reservation() {
        let len = 9 * MIB;
        // A page more than the range, so that no other test's range starts
        // where it ends.
        let base = reserve(len + 0x1_0000);
        touch_reserved(base, len);
        assert_eq!(state(base).0, MEM_RESERVE, "nothing committed at the reservation");
        assert!(committed_on_touch(base + 3 * MIB, 4096), "the title's memory before its first touch");
        assert!(!committed_on_touch(base + len, 1), "past it, not");

        let at = base + 3 * MIB + 0x1238;
        // SAFETY: memory of the reservation: the first read faults and the
        // handler commits it.
        let read = unsafe { std::ptr::read_volatile(at as *const u64) };
        assert_eq!(read, 0, "a fresh commit reads zero");
        let (from, to) = chunk_around(at & !(PAGE - 1), base, base + len, CHUNK);
        assert_eq!(to - from, CHUNK);
        assert_eq!(state(at).0, MEM_COMMIT);
        assert_eq!(state(from), (MEM_COMMIT, from, to - from), "exactly the chunk");
        if from > base {
            assert_eq!(state(from - 1).0, MEM_RESERVE, "below the chunk: reserved");
        }
        assert_eq!(state(to).0, MEM_RESERVE, "above the chunk: reserved");
        // A write in the chunk: no fault, no other commit.
        // SAFETY: committed memory of ours.
        unsafe { std::ptr::write_volatile((from + 8) as *mut u64, 7) };
        assert_eq!(state(to).0, MEM_RESERVE);

        // The kernel does not fault: its read of a page not touched fails,
        // then succeeds once the range is committed for it.
        use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let far = base + 8 * MIB;
        assert_eq!(state(far).0, MEM_RESERVE);
        let mut out = [1u8; 64];
        let mut done = 0;
        // SAFETY: our buffer; the kernel checks the source.
        let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), far as *const _, out.as_mut_ptr().cast(), 64, &mut done) };
        assert_eq!(ok, 0, "the kernel's copy of a page not touched fails");
        assert!(commit_for_kernel(far, 64));
        // SAFETY: as above.
        let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), far as *const _, out.as_mut_ptr().cast(), 64, &mut done) };
        assert_ne!(ok, 0);
        assert_eq!(out, [0u8; 64]);
        assert!(!commit_for_kernel(reserve(MIB), 64), "memory of no first-touch range: nothing");
    }

    /// A write-watched reservation whose pages are not committed is asked
    /// about as before (`crate::watch` asks the kernel which pages were
    /// written; if the asking failed the memory would be taken for a view):
    /// the asking succeeds over reserved pages, and reports the page a first
    /// touch committed and wrote.
    #[test]
    fn write_watch_over_reserved_pages_answers_and_sees_a_first_touch() {
        use windows_sys::Win32::System::Memory::GetWriteWatch;
        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        let len = 4 * MIB;
        // SAFETY: a fresh reservation of our own, never released.
        let base = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        touch_reserved(base, len);
        let ask = || {
            let mut found = vec![0usize; len / PAGE];
            let (mut count, mut granularity) = (found.len(), 0u32);
            // SAFETY: the answer buffer holds `count` entries.
            let r = unsafe { GetWriteWatch(1, base as *const _, len, found.as_mut_ptr().cast(), &mut count, &mut granularity) };
            (r, found[..count].to_vec())
        };
        assert_eq!(ask(), (0, vec![]), "answered, nothing written");
        let at = base + MIB + 0x40;
        // SAFETY: the first write faults and the handler commits its chunk.
        unsafe { std::ptr::write_volatile(at as *mut u32, 5) };
        assert_eq!(ask(), (0, vec![at & !(PAGE - 1)]), "the touched page, and only it");
    }

    /// The write-combined heap, the switch off and then on (one test: the
    /// heap is the process's one): off, an allocation is committed when it
    /// is handed out, as before; on, not until its first touch, which
    /// commits the chunk around it within the allocation (an allocation
    /// smaller than a chunk whole); a free gives its pages back either way.
    #[test]
    fn the_heap_commits_at_hand_out_when_off_and_at_first_touch_when_on() {
        const OWNER: usize = 0x5A5A_0000;
        let len = 16 * MIB;
        let base = reserve(len);
        arm(OWNER);
        reserved_as(base, len, PAGE_READWRITE, false);

        // Off: committed at hand-out, given back at the free.
        let a = base + 0x1_0000;
        allocated(OWNER, a, 3 * MIB);
        assert_eq!(state(a), (MEM_COMMIT, a, 3 * MIB), "off: the allocation committed when handed out");
        freeing(OWNER, a);
        assert_eq!(state(a).0, MEM_RESERVE, "given back at its free");

        // On: nothing at hand-out.
        WC_TOUCH.store(true, Relaxed);
        let big = base + 4 * MIB + 0x3000;
        allocated(OWNER, big, 5 * MIB);
        assert_eq!(state(big).0, MEM_RESERVE, "on: not committed when handed out");
        assert!(committed_on_touch(big + MIB, 4096), "a live allocation is the title's before its first touch");
        assert!(!committed_on_touch(base + 12 * MIB, 4096), "outside a live allocation, not");
        let at = big + 2 * MIB + 0x10;
        // SAFETY: memory of a live allocation: the first write faults and
        // the handler commits its chunk.
        unsafe { std::ptr::write_volatile(at as *mut u8, 9) };
        let (from, to) = chunk_around(at & !(PAGE - 1), big & !(PAGE - 1), (big + 5 * MIB).next_multiple_of(PAGE), CHUNK);
        assert_eq!(state(at).0, MEM_COMMIT);
        assert_eq!(state(from), (MEM_COMMIT, from, to - from), "on: the chunk around the touch");
        assert_eq!(to - from, CHUNK);
        assert_eq!(state(big).0, MEM_RESERVE, "the allocation's untouched start stays reserved");

        let small = base + 12 * MIB;
        allocated(OWNER, small, 40_000);
        // SAFETY: as above.
        assert_eq!(unsafe { std::ptr::read_volatile((small + 39_000) as *const u8) }, 0);
        assert_eq!(state(small), (MEM_COMMIT, small, 40_000usize.next_multiple_of(PAGE)), "smaller than a chunk: whole");

        freeing(OWNER, big);
        freeing(OWNER, small);
        assert_eq!(state(at).0, MEM_RESERVE, "given back at its free");
        assert_eq!(state(small).0, MEM_RESERVE);
        WC_TOUCH.store(false, Relaxed);
    }
}
