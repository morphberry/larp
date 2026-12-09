//! Names for the process's big private memory, in the log, with no cost on
//! any frame or any allocation.
//!
//! A reservation or commit of [`THRESHOLD`] bytes or more (the title's
//! `XMemVirtualAlloc` reservations, the pager's arena, the write-combined
//! heap, the low-4-GiB cushion) is recorded once, when it is made: its base,
//! its size and its tag, in a small fixed table ([`record`]). Nothing is
//! recorded below the threshold, per allocation or per frame.
//!
//! A thread of its own wakes every [`EVERY`] and once at world entry
//! ([`world_entry`]); it is never a frame's or a title thread. It writes one
//! line per tag under the target `larp_gpu::memtags`: the count of ranges, the
//! megabytes reserved and committed, read with `VirtualQuery` over the
//! recorded ranges only. A range found released is dropped from the table.
//!
//! The same wake also names what the table cannot: the large private
//! allocations nobody recorded ("the 1 GiB blocks"). One walk of the address
//! space groups the regions by allocation and says, for each private
//! allocation of [`SWEEP_MIN`] bytes or more outside the recorded ranges,
//! whether the process's allocator owns it (mimalloc reserves its arenas
//! 1 GiB and then 2 GiB at a time; the binary hands in the question,
//! [`set_allocator_probe`]), and counts the smaller ones by size class. The
//! walk costs a few milliseconds on that thread, once a minute.
//!
//! Counts that already exist elsewhere join the lines as gauges
//! ([`register_gauge`]): a function read on the same thread, nothing kept
//! beside it.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// A reservation or commit of this many bytes is recorded.
pub const THRESHOLD: usize = 64 << 20;

/// How often the summary is written, besides world entry.
const EVERY: Duration = Duration::from_secs(60);

/// Private allocations of this many bytes and more outside the recorded
/// ranges are named by the sweep.
const SWEEP_MIN: usize = 64 << 20;

/// What a recorded range is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Tag {
    /// A reservation of the title's through `XMemVirtualAlloc`, none of the kinds below.
    XmemReserve = 1,
    /// The title's write-combined heap, committed as its allocator hands out.
    XmemWcHeap,
    /// A 64 KiB-page reservation the title maps physical pages into (its alias pool).
    XmemPlaceholder,
    /// A 32-bit address reservation (low 4 GiB).
    Xmem32Bit,
    /// The pager's arena (streamed memory's hand-outs).
    PagerArena,
    /// The cushion kept free below 4 GiB for the title's 32-bit allocations.
    Low4gCushion,
}

const NAMES: [&str; 7] =
    ["", "xmem-reserve", "xmem-wc-heap", "xmem-placeholder", "xmem-32bit", "pager-arena", "low4g-cushion"];

impl Tag {
    fn from(n: u8) -> Option<Tag> {
        Some(match n {
            1 => Tag::XmemReserve,
            2 => Tag::XmemWcHeap,
            3 => Tag::XmemPlaceholder,
            4 => Tag::Xmem32Bit,
            5 => Tag::PagerArena,
            6 => Tag::Low4gCushion,
            _ => return None,
        })
    }
}

/// The table's size: the title makes a few dozen such reservations.
const SLOTS: usize = 128;

struct Slot {
    base: AtomicUsize,
    size: AtomicUsize,
    tag: AtomicU8,
}

/// The table: a slot is written once (size and tag, then base, which says it
/// is whole), retagged in place, or emptied (base 0) when its range is found
/// released.
struct Table {
    slots: [Slot; SLOTS],
    next: AtomicUsize,
    lost: AtomicUsize,
}

impl Table {
    const fn new() -> Table {
        Table {
            slots: [const { Slot { base: AtomicUsize::new(0), size: AtomicUsize::new(0), tag: AtomicU8::new(0) } }; SLOTS],
            next: AtomicUsize::new(0),
            lost: AtomicUsize::new(0),
        }
    }

    fn record(&self, tag: Tag, base: usize, size: usize) {
        if base == 0 || size < THRESHOLD {
            return;
        }
        // The same range again (the pager's arena, first a reservation of
        // the title's): the more specific tag replaces the first.
        let used = self.next.load(Acquire).min(SLOTS);
        for s in &self.slots[..used] {
            if s.base.load(Acquire) == base {
                s.size.store(size, Relaxed);
                s.tag.store(tag as u8, Release);
                return;
            }
        }
        let i = self.next.fetch_add(1, Relaxed);
        let Some(s) = self.slots.get(i) else {
            self.lost.fetch_add(1, Relaxed);
            return;
        };
        s.size.store(size, Relaxed);
        s.tag.store(tag as u8, Relaxed);
        s.base.store(base, Release);
    }

    /// The recorded ranges now: slot, base, size, tag.
    fn ranges(&self) -> Vec<(usize, usize, usize, Tag)> {
        let used = self.next.load(Acquire).min(SLOTS);
        (0..used)
            .filter_map(|i| {
                let s = &self.slots[i];
                let base = s.base.load(Acquire);
                (base != 0).then(|| Some((i, base, s.size.load(Relaxed), Tag::from(s.tag.load(Relaxed))?))).flatten()
            })
            .collect()
    }
}

static TABLE: Table = Table::new();

/// A range of [`THRESHOLD`] bytes or more was reserved or committed at
/// `base`: said once, here. A smaller one is not recorded.
pub fn record(tag: Tag, base: usize, size: usize) {
    if !crate::diag::tags() {
        return;
    }
    TABLE.record(tag, base, size);
    start();
}

/// The world's load is over: the summary is written now, once.
pub fn world_entry() {
    if !crate::diag::tags() {
        return;
    }
    start();
    WORLD.store(true, Relaxed);
    if let Some(t) = THREAD.get() {
        t.unpark();
    }
}

type Probe = fn(usize) -> bool;
static PROBE: OnceLock<Probe> = OnceLock::new();

/// The binary's question "does the process's allocator own this address?",
/// for the sweep's naming of the allocator's arenas.
pub fn set_allocator_probe(probe: Probe) {
    let _ = PROBE.set(probe);
}

static GAUGES: Mutex<Vec<(&'static str, fn() -> u64)>> = Mutex::new(Vec::new());

/// A count kept elsewhere (bytes), read on the summary's thread and written
/// in its lines as `name`.
pub fn register_gauge(name: &'static str, read: fn() -> u64) {
    let mut gauges = GAUGES.lock().unwrap_or_else(|e| e.into_inner());
    if !gauges.iter().any(|g| g.0 == name) {
        gauges.push((name, read));
    }
}

static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

/// Starts the summary thread (once); `crate::memsites` asks at its install.
pub(crate) fn start() {
    THREAD.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("memtags".into()).spawn(|| {
            // The thread's own wake times: the first line one period after
            // the first record, then every period; an unpark (world entry)
            // writes at once and does not move the period.
            let mut next = std::time::Instant::now() + EVERY;
            loop {
                let now = std::time::Instant::now();
                if now < next {
                    std::thread::park_timeout(next - now);
                    if WORLD.swap(false, Relaxed) {
                        summary("world entry");
                    }
                    if std::time::Instant::now() < next {
                        continue;
                    }
                }
                summary("every 60 s");
                next = std::time::Instant::now() + EVERY;
            }
        });
        match spawned {
            Ok(handle) => handle.thread().clone(),
            Err(_) => std::thread::current(),
        }
    });
}

static WORLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What a range's pages hold: reserved bytes, committed bytes, and whether
/// the range is released (nothing of it is any more ours to name).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Held {
    reserved: usize,
    committed: usize,
    released: bool,
}

/// The pages of `[base, base + size)` by `query` (the region at an address).
fn held(base: usize, size: usize, query: &mut impl FnMut(usize) -> Option<Region>) -> Held {
    let end = base.saturating_add(size);
    let mut at = base;
    let mut h = Held::default();
    let mut any = false;
    while at < end {
        let Some(r) = query(at).filter(|r| r.len != 0) else { break };
        let next = r.start.saturating_add(r.len).min(end);
        if !r.free {
            any = true;
            h.reserved += next - at;
            if r.committed {
                h.committed += next - at;
            }
        }
        if next <= at {
            break;
        }
        at = next;
    }
    h.released = !any;
    h
}

/// One region of the address space, as `VirtualQuery` tells it.
#[derive(Debug, Clone, Copy)]
struct Region {
    start: usize,
    len: usize,
    alloc_base: usize,
    free: bool,
    committed: bool,
    private: bool,
}

fn query(at: usize) -> Option<Region> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_FREE, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery,
    };
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: queries our own address space into `info`.
    let known = unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
    known.then(|| Region {
        start: info.BaseAddress as usize,
        len: info.RegionSize,
        alloc_base: info.AllocationBase as usize,
        free: info.State == MEM_FREE,
        committed: info.State == MEM_COMMIT,
        private: info.Type == MEM_PRIVATE,
    })
}

/// A named group's totals.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Sum {
    count: usize,
    reserved: usize,
    committed: usize,
}

impl Sum {
    fn add(&mut self, h: Held) {
        self.count += 1;
        self.reserved += h.reserved;
        self.committed += h.committed;
    }
}

const MB: usize = 1 << 20;

/// Writes the lines: one per tag with a live range, then the sweep's, then
/// the gauges'.
fn summary(why: &str) {
    let mut by_tag = [Sum::default(); NAMES.len()];
    let mut inside: Vec<(usize, usize)> = Vec::new();
    for (slot, base, size, tag) in TABLE.ranges() {
        let h = held(base, size, &mut query);
        if h.released {
            // Freed since: the slot is empty again for the table's reader.
            TABLE.slots[slot].base.store(0, Release);
            continue;
        }
        by_tag[tag as usize].add(h);
        inside.push((base, base + size));
    }
    for (n, sum) in by_tag.iter().enumerate() {
        if sum.count > 0 {
            tracing::info!(
                tag = NAMES[n],
                count = sum.count,
                reserved_mb = sum.reserved / MB,
                committed_mb = sum.committed / MB,
                why,
                "memtags"
            );
        }
    }
    let lost = TABLE.lost.load(Relaxed);
    if lost > 0 {
        tracing::info!(lost, "memtags: ranges not recorded (table full)");
    }
    // The card-API heaps and buffers in the PC's memory are counted as they
    // are made and destroyed (`crate::hostmem`); their line joins here.
    {
        let a = crate::hostmem::now();
        let pools: Vec<String> = a
            .largest(crate::hostmem::Place::Pc)
            .iter()
            .map(|(p, b)| format!("{} {} MB", p.name(), b / MB as u64))
            .collect();
        tracing::info!(
            total_mb = a.total(crate::hostmem::Place::Pc) / MB as u64,
            pools = pools.join(", "),
            why,
            "memtags: device heaps and buffers in the PC's memory, by pool"
        );
    }
    sweep(&inside, why);
    for (name, read) in GAUGES.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        tracing::info!(tag = *name, bytes_mb = read() / MB as u64, why, "memtags: gauge");
    }
    // `LARP_DIAG_MEM=1`: the sites behind the big memory (off: one flag read).
    crate::memsites::report(why);
}

/// The name memtags gives the allocation at `[base, base + reserved)`: a
/// recorded tag, a card-API object's label, or the allocator's arena.
pub(crate) fn label_of(base: usize, reserved: usize) -> Option<String> {
    let end = base.saturating_add(reserved);
    for (_, b, size, tag) in TABLE.ranges() {
        if base < b.saturating_add(size) && b < end {
            return Some(NAMES[tag as usize].to_owned());
        }
    }
    for (lo, _, label) in crate::d3dtags::cpu_ranges() {
        if lo >= base && lo < end {
            return Some(label);
        }
    }
    PROBE.get().is_some_and(|p| p(base)).then(|| "allocator-arena (mimalloc)".to_owned())
}

/// Groups of the sweep: private allocations outside the recorded ranges.
#[derive(Debug, Default, PartialEq, Eq)]
struct Swept {
    /// Of [`SWEEP_MIN`] bytes and more, the allocator's (by the probe) and the rest.
    arena: Sum,
    unnamed_big: Sum,
    /// Smaller: 1 MiB to the minimum, 64 KiB to 1 MiB, under 64 KiB.
    mid: Sum,
    small: Sum,
    tiny: Sum,
    /// Bases of the big unnamed ones, largest first, for the line.
    big: Vec<(usize, usize, usize)>,
    /// Allocations holding a card-API object's CPU-visible range, by its
    /// `d3d12-<purpose>-<heap type>` label (`crate::d3dtags`), whatever their size.
    d3d: std::collections::BTreeMap<String, Sum>,
}

/// One walk of the address space from 4 GiB, by `query`, grouping the
/// private regions into allocations (by their allocation base) and
/// classifying those outside `inside` by their whole size.
fn sweep_with(
    query: &mut impl FnMut(usize) -> Option<Region>,
    inside: &[(usize, usize)],
    owned: impl Fn(usize) -> bool,
    named: &std::collections::BTreeMap<usize, String>,
    from: usize,
    to: usize,
) -> Swept {
    let mut out = Swept::default();
    // (allocation base, reserved, committed) of the allocation being read.
    let mut cur: Option<(usize, usize, usize)> = None;
    let mut at = from;
    let flush = |cur: &mut Option<(usize, usize, usize)>, out: &mut Swept| {
        let Some((base, reserved, committed)) = cur.take() else { return };
        if inside.iter().any(|&(a, b)| base >= a && base < b) {
            return;
        }
        let h = Held { reserved, committed, released: false };
        if let Some(label) = named.get(&base) {
            out.d3d.entry(label.clone()).or_default().add(h);
        } else if reserved >= SWEEP_MIN {
            if owned(base) {
                out.arena.add(h);
            } else {
                out.unnamed_big.add(h);
                out.big.push((base, reserved, committed));
            }
        } else if reserved >= MB {
            out.mid.add(h);
        } else if reserved >= 64 << 10 {
            out.small.add(h);
        } else {
            out.tiny.add(h);
        }
    };
    while at < to {
        let Some(r) = query(at).filter(|r| r.len != 0) else { break };
        let next = r.start.saturating_add(r.len);
        if !r.free && r.private {
            match &mut cur {
                Some((base, reserved, committed)) if *base == r.alloc_base => {
                    *reserved += r.len;
                    if r.committed {
                        *committed += r.len;
                    }
                }
                _ => {
                    flush(&mut cur, &mut out);
                    cur = Some((r.alloc_base, r.len, if r.committed { r.len } else { 0 }));
                }
            }
        } else {
            flush(&mut cur, &mut out);
        }
        if next <= at {
            break;
        }
        at = next;
    }
    flush(&mut cur, &mut out);
    out.big.sort_by_key(|b| std::cmp::Reverse(b.1));
    out
}

fn sweep(inside: &[(usize, usize)], why: &str) {
    let started = std::time::Instant::now();
    let probe = PROBE.get().copied();
    // The allocations the card API's CPU-visible objects lie in (noted at creation, `crate::d3dtags`).
    let mut named = std::collections::BTreeMap::new();
    for (lo, _, label) in crate::d3dtags::cpu_ranges() {
        if let Some(r) = query(lo).filter(|r| !r.free && r.private) {
            named.entry(r.alloc_base).or_insert(label);
        }
    }
    let swept = sweep_with(&mut query, inside, |base| probe.is_some_and(|p| p(base)), &named, 4 << 30, 0x7fff_0000_0000);
    let line = |name: &str, s: &Sum| {
        tracing::info!(
            tag = name,
            count = s.count,
            reserved_mb = s.reserved / MB,
            committed_mb = s.committed / MB,
            why,
            "memtags: sweep"
        )
    };
    line("allocator-arenas", &swept.arena);
    line("private-big-unnamed", &swept.unnamed_big);
    line("private-1mb-to-64mb", &swept.mid);
    line("private-64kb-to-1mb", &swept.small);
    line("private-under-64kb", &swept.tiny);
    for (label, s) in &swept.d3d {
        line(label, s);
    }
    // The card API's allocations of 1 MiB or more by purpose, kind and heap type, noted at creation.
    for (purpose, kind, heap_type, count, bytes, cpu) in crate::d3dtags::totals() {
        tracing::info!(purpose, kind, heap_type, count, size_mb = bytes / MB as u64, cpu_visible = cpu, why, "memtags: d3d12 by purpose");
    }
    for (base, reserved, committed) in swept.big.iter().take(8) {
        tracing::info!(
            base = format_args!("{base:#x}"),
            reserved_mb = reserved / MB,
            committed_mb = committed / MB,
            "memtags: sweep, big unnamed allocation"
        );
    }
    tracing::info!(walk_ms = started.elapsed().as_millis() as u64, "memtags: sweep done");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn free(start: usize, len: usize) -> Region {
        Region { start, len, alloc_base: 0, free: true, committed: false, private: false }
    }
    fn private(start: usize, len: usize, alloc_base: usize, committed: bool) -> Region {
        Region { start, len, alloc_base, free: false, committed, private: true }
    }

    /// A map by regions: the region holding an address, and where there is
    /// none a free region up to the next one (as `VirtualQuery` covers the
    /// whole address space).
    fn map(regions: Vec<Region>) -> impl FnMut(usize) -> Option<Region> {
        move |at| {
            if let Some(r) = regions.iter().copied().find(|r| r.start <= at && at < r.start + r.len) {
                return Some(r);
            }
            let next = regions.iter().map(|r| r.start).filter(|&s| s > at).min().unwrap_or(usize::MAX / 2);
            Some(free(at, next - at))
        }
    }

    #[test]
    fn a_small_range_is_not_recorded_and_a_big_one_is_once() {
        let t = Table::new();
        t.record(Tag::XmemReserve, 0x1000_0000, THRESHOLD - 1);
        assert!(t.ranges().is_empty());
        t.record(Tag::XmemReserve, 0x1000_0000, THRESHOLD);
        t.record(Tag::PagerArena, 0x1000_0000, 2 * THRESHOLD);
        let r = t.ranges();
        assert_eq!(r.len(), 1, "the same base retags, it does not add");
        assert_eq!((r[0].2, r[0].3), (2 * THRESHOLD, Tag::PagerArena));
    }

    #[test]
    fn a_full_table_counts_what_it_lost() {
        let t = Table::new();
        for i in 0..SLOTS + 3 {
            t.record(Tag::XmemReserve, 0x1_0000_0000 + i * 0x1000_0000, THRESHOLD);
        }
        assert_eq!(t.ranges().len(), SLOTS);
        assert_eq!(t.lost.load(Relaxed), 3);
    }

    #[test]
    fn a_range_reads_its_reserved_and_committed_bytes_and_free_means_released() {
        let mut q = map(vec![
            private(0x1000, 0x3000, 0x1000, true),
            private(0x4000, 0x1000, 0x1000, false),
            free(0x5000, 0x1000),
        ]);
        let h = held(0x1000, 0x4000, &mut q);
        assert_eq!(h, Held { reserved: 0x4000, committed: 0x3000, released: false });
        let gone = held(0x5000, 0x1000, &mut q);
        assert!(gone.released);
    }

    #[test]
    fn the_sweep_names_the_allocators_blocks_and_counts_the_rest_by_size() {
        let gib = 1usize << 30;
        let a = 0x100_0000_0000;
        let regions = vec![
            // An allocation of 1 GiB in two regions (a hole decommitted).
            private(a, 512 << 20, a, true),
            private(a + (512 << 20), 512 << 20, a, false),
            free(a + gib, 0x10000),
            // One the probe does not own, 128 MiB.
            private(a + gib + 0x10000, 128 << 20, a + gib + 0x10000, true),
            free(a + gib + 0x10000 + (128 << 20), 0x10000),
            // A recorded one (inside), 256 MiB.
            private(a + 2 * gib, 256 << 20, a + 2 * gib, true),
            free(a + 2 * gib + (256 << 20), 0x10000),
            // Small ones.
            private(a + 3 * gib, 2 << 20, a + 3 * gib, true),
            free(a + 3 * gib + (2 << 20), 0x10000),
            private(a + 4 * gib, 0x10000, a + 4 * gib, true),
            free(a + 4 * gib + 0x10000, 0x10000),
            private(a + 5 * gib, 0x2000, a + 5 * gib, true),
            free(a + 5 * gib + 0x2000, 1 << 30),
        ];
        let mut q = map(regions);
        let inside = [(a + 2 * gib, a + 2 * gib + (256 << 20))];
        let s = sweep_with(&mut q, &inside, |base| base == a, &Default::default(), a, a + 6 * gib + (1 << 30));
        assert_eq!(s.arena, Sum { count: 1, reserved: gib, committed: 512 << 20 });
        assert_eq!(s.unnamed_big.count, 1);
        assert_eq!(s.unnamed_big.reserved, 128 << 20);
        assert_eq!(s.mid.count, 1);
        assert_eq!(s.small.count, 1, "64 KiB is the small class's first size");
        assert_eq!(s.tiny.count, 1);
        // The unnamed 128 MiB block holds a card-API object's CPU-visible range: named by its label.
        let named = std::collections::BTreeMap::from([(a + gib + 0x10000, "d3d12-bind-upload".to_owned())]);
        let s = sweep_with(&mut q, &inside, |base| base == a, &named, a, a + 6 * gib + (1 << 30));
        assert_eq!(s.unnamed_big.count, 0);
        assert_eq!(s.d3d["d3d12-bind-upload"], Sum { count: 1, reserved: 128 << 20, committed: 128 << 20 });
        assert_eq!(s.arena.count, 1);
    }
}
