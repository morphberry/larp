//! `LARP_DIAG_MEM=1`: who in the process reserves, commits and maps its big
//! memory, and how much of what is committed is in the working set.
//!
//! Off (the variable unset or not `1`): nothing is patched and nothing runs;
//! [`report`] is one load of a flag on the `memtags` thread.
//!
//! On, [`install_from_env`] patches, once at start, the system-call stubs
//! every reservation, commit and mapping of the process ends in, wherever it
//! starts (our code, mimalloc, the title's heaps, d3d12core, the NVIDIA
//! driver, DirectStorage, audio, the ntdll heaps):
//! `NtAllocateVirtualMemory` (VirtualAlloc), `NtAllocateVirtualMemoryEx`
//! (VirtualAlloc2), `NtMapViewOfSection` (MapViewOfFile),
//! `NtMapViewOfSectionEx` (MapViewOfFile3), `NtCreateSection(Ex)` (a
//! page-file section is charged when it is made) in ntdll, and
//! `NtGdiDdDDILock2` in win32u (a graphics allocation the kernel maps into
//! the process, which no user call above sees). The patch is one aligned
//! 8-byte store over the stub's `test` instruction (an instruction boundary
//! for every thread), a relative jump to a relay page near the module; the
//! original call goes through a stub of our own with the same system-call
//! number. A stub that is not the known shape is left alone and said.
//!
//! A call of [`MIN`] bytes or more is counted, after it succeeded: the first
//! return address outside ntdll, kernelbase and kernel32 is its site, the
//! next one in another module (in larp.exe: the next frame) its caller. One
//! fixed table, made at start, adds calls and bytes per site and caller; a
//! second notes which site made each allocation base. No string, no heap
//! allocation and no lock but the tables' own is taken on the call's thread.
//!
//! [`report`] runs on the `memtags` thread with its lines (world entry and
//! every 60 s) under the target `larp_gpu::memsites`: the top
//! [`TOP_SITES`] sites by what they hold now (allocations still there,
//! committed), then by what they asked for, with module and offset (larp.exe
//! offsets resolve against its pdb offline); then the [`TOP_REGIONS`]
//! largest committed private allocations, each with its pages in the working
//! set (QueryWorkingSetEx) and its site where one was seen. Committed pages
//! not in the working set were never touched, were trimmed, or were reset
//! (`MEM_RESET`/`DiscardVirtualMemory`); the process and system lines beside
//! them (available physical memory) tell trimming apart.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Calls of this many bytes and more are counted.
pub const MIN: usize = 1 << 20;
/// Sites written per report.
const TOP_SITES: usize = 30;
/// Allocations whose pages are read per report.
const TOP_REGIONS: usize = 20;
const SITE_SLOTS: usize = 4096;
const REGION_SLOTS: usize = 1 << 16;
/// Frames read per counted call.
const FRAMES: usize = 32;
const MB: u64 = 1 << 20;

/// Which of the patched calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Call {
    Alloc = 0,
    AllocEx,
    Map,
    MapEx,
    Section,
    SectionEx,
    Lock2,
}

const CALLS: [&str; 7] = [
    "NtAllocateVirtualMemory",
    "NtAllocateVirtualMemoryEx",
    "NtMapViewOfSection",
    "NtMapViewOfSectionEx",
    "NtCreateSection",
    "NtCreateSectionEx",
    "NtGdiDdDDILock2",
];

/// What a counted call did (bits).
pub(crate) const RESERVE: u8 = 1;
pub(crate) const COMMIT: u8 = 2;
pub(crate) const MAP: u8 = 4;
pub(crate) const SECTION: u8 = 8;
pub(crate) const LOCK: u8 = 16;

/// One counted call.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Event {
    pub site: usize,
    pub via: usize,
    pub api: usize,
    pub call: u8,
    pub what: u8,
    /// The allocation's base (0 for a section), noted beside the site.
    #[allow(dead_code)]
    pub base: usize,
    pub len: usize,
    pub kind: u32,
    pub protect: u32,
}

/// What one site and caller asked for, all told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Site {
    pub site: usize,
    pub via: usize,
    /// The last system frame before the site (the API it called), first seen.
    pub api: usize,
    pub calls: u64,
    pub reserved: u64,
    pub committed: u64,
    pub mapped: u64,
    pub sections: u64,
    pub locked: u64,
    /// Allocation types and protections seen, or-ed.
    pub kinds: u32,
    pub protects: u32,
    /// Which calls (bit per [`Call`]).
    pub how: u8,
}

impl Site {
    fn fold(&mut self, e: &Event) {
        let len = e.len as u64;
        self.calls += 1;
        if e.what & RESERVE != 0 {
            self.reserved += len;
        }
        if e.what & COMMIT != 0 {
            self.committed += len;
        }
        if e.what & MAP != 0 {
            self.mapped += len;
        }
        if e.what & SECTION != 0 {
            self.sections += len;
        }
        if e.what & LOCK != 0 {
            self.locked += len;
        }
        self.kinds |= e.kind;
        self.protects |= e.protect;
        self.how |= 1u8.checked_shl(e.call as u32).unwrap_or(0);
    }
}

fn mix(a: usize, b: usize) -> usize {
    let x = (a as u64) ^ (b as u64).rotate_left(29);
    (x.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 17) as usize
}

/// The sites, in a fixed open-addressed table; what does not fit goes to
/// `overflow`.
pub(crate) struct Sites {
    slots: Box<[Site]>,
    used: usize,
    pub overflow: Site,
}

/// Probes per lookup: a key not placed within them goes to the overflow,
/// always the same way.
const PROBES: usize = 64;

impl Sites {
    pub fn new(n: usize) -> Sites {
        let n = n.next_power_of_two().max(4);
        Sites { slots: vec![Site::default(); n].into_boxed_slice(), used: 0, overflow: Site::default() }
    }

    /// Adds the call to its site's slot; the slot, or `None` for the overflow.
    pub fn add(&mut self, e: &Event) -> Option<u32> {
        let mask = self.slots.len() - 1;
        let full = self.used * 8 >= self.slots.len() * 7;
        let mut i = mix(e.site, e.via) & mask;
        for _ in 0..PROBES.min(self.slots.len()) {
            let s = &mut self.slots[i];
            if s.calls == 0 {
                // A new key: only while the table is under 7/8 full.
                if full {
                    break;
                }
                *s = Site { site: e.site, via: e.via, api: e.api, ..Site::default() };
                s.fold(e);
                self.used += 1;
                return Some(i as u32);
            }
            if s.site == e.site && s.via == e.via {
                s.fold(e);
                return Some(i as u32);
            }
            i = (i + 1) & mask;
        }
        self.overflow.fold(e);
        None
    }

    #[cfg(test)]
    pub fn get(&self, i: u32) -> Option<&Site> {
        self.slots.get(i as usize).filter(|s| s.calls != 0)
    }

    /// The used slots, with their index.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &Site)> {
        self.slots.iter().enumerate().filter(|(_, s)| s.calls != 0).map(|(i, s)| (i as u32, s))
    }
}

/// Which site made an allocation base.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Reg {
    pub base: usize,
    pub len: usize,
    pub site: u32,
    pub stamp: u32,
}

const EMPTY: usize = 0;
const GONE: usize = 1;

/// Allocation bases by site, open-addressed with tombstones, fixed size.
pub(crate) struct Regions {
    slots: Box<[Reg]>,
    scratch: Box<[Reg]>,
    live: usize,
    gone: usize,
    pub lost: u64,
    pub stamp: u32,
}

impl Regions {
    pub fn new(n: usize) -> Regions {
        let n = n.next_power_of_two().max(4);
        Regions {
            slots: vec![Reg::default(); n].into_boxed_slice(),
            scratch: vec![Reg::default(); n].into_boxed_slice(),
            live: 0,
            gone: 0,
            lost: 0,
            stamp: 0,
        }
    }

    fn start(&self, base: usize) -> usize {
        mix(base >> 12, 0) & (self.slots.len() - 1)
    }

    /// The base's entry is (re)made: a base used again takes its new site.
    pub fn put(&mut self, base: usize, len: usize, site: u32) {
        if base <= GONE {
            return;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let mask = self.slots.len() - 1;
        let mut i = self.start(base);
        let mut tomb = None;
        for _ in 0..self.slots.len() {
            let r = self.slots[i];
            if r.base == base {
                self.slots[i] = Reg { base, len, site, stamp: self.stamp };
                return;
            }
            if r.base == GONE && tomb.is_none() {
                tomb = Some(i);
            }
            if r.base == EMPTY {
                break;
            }
            i = (i + 1) & mask;
        }
        if (self.live + self.gone) * 4 >= self.slots.len() * 3 && tomb.is_none() {
            self.lost += 1;
            return;
        }
        let at = match tomb {
            Some(t) => {
                self.gone -= 1;
                t
            }
            None => i,
        };
        if self.slots[at].base != EMPTY && self.slots[at].base != GONE {
            self.lost += 1;
            return;
        }
        self.slots[at] = Reg { base, len, site, stamp: self.stamp };
        self.live += 1;
    }

    #[cfg(test)]
    pub fn get(&self, base: usize) -> Option<Reg> {
        let mask = self.slots.len() - 1;
        let mut i = self.start(base);
        for _ in 0..self.slots.len() {
            let r = self.slots[i];
            if r.base == base {
                return Some(r);
            }
            if r.base == EMPTY {
                return None;
            }
            i = (i + 1) & mask;
        }
        None
    }

    /// Drops the entries made by stamp `upto` or before whose base `alive`
    /// no longer says is an allocation; rebuilds when tombstones pile up.
    /// No allocation.
    pub fn prune(&mut self, upto: u32, alive: impl Fn(usize) -> bool) {
        for r in self.slots.iter_mut() {
            if r.base > GONE && r.stamp <= upto && !alive(r.base) {
                r.base = GONE;
                self.live -= 1;
                self.gone += 1;
            }
        }
        if self.gone * 4 > self.slots.len() {
            let mut n = 0;
            for r in self.slots.iter() {
                if r.base > GONE {
                    self.scratch[n] = *r;
                    n += 1;
                }
            }
            self.slots.fill(Reg::default());
            self.live = 0;
            self.gone = 0;
            let keep = self.stamp;
            for k in 0..n {
                let r = self.scratch[k];
                self.stamp = r.stamp.wrapping_sub(1);
                self.put(r.base, r.len, r.site);
            }
            self.stamp = keep;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Reg> {
        self.slots.iter().filter(|r| r.base > GONE)
    }

    pub fn live(&self) -> usize {
        self.live
    }
}

/// The site and caller among a call's return addresses: past our own
/// frames and the system's; `module` gives an address's module base (0 for
/// none), `own` is larp.exe's.
pub(crate) fn choose(
    frames: &[usize],
    ours: impl Fn(usize) -> bool,
    system: impl Fn(usize) -> bool,
    module: impl Fn(usize) -> usize,
    own: usize,
) -> (usize, usize, usize) {
    // Frame 0 is always the hook's own (the capture's return address).
    let mut i = 1.min(frames.len());
    while i < frames.len() && ours(frames[i]) {
        i += 1;
    }
    let first = i;
    while i < frames.len() && system(frames[i]) {
        i += 1;
    }
    if i >= frames.len() {
        // All system: the first system frame and the one after it.
        return (frames.get(first).copied().unwrap_or(0), frames.get(first + 1).copied().unwrap_or(0), 0);
    }
    let api = if i > first { frames[i - 1] } else { 0 };
    let site = frames[i];
    let m = module(site);
    let next = frames.get(i + 1).copied().unwrap_or(0);
    let via = if m != 0 && m == own {
        next
    } else {
        frames[i + 1..].iter().copied().find(|&f| !system(f) && module(f) != m).unwrap_or(next)
    };
    (site, via, api)
}

/// The order of the report: what a site holds now, then what it asked for.
pub(crate) fn rank(sites: &mut [(Site, u64, u64, u64)]) {
    // (site, live allocations, live reserved, live committed)
    sites.sort_by(|a, b| {
        b.3.cmp(&a.3)
            .then(b.0.committed.cmp(&a.0.committed))
            .then((b.0.reserved + b.0.mapped + b.0.sections).cmp(&(a.0.reserved + a.0.mapped + a.0.sections)))
    });
}

/// Pages by the working-set flags QueryWorkingSetEx gives: (in the working
/// set, of them shared, locked, large).
pub(crate) fn ws_count(flags: impl Iterator<Item = usize>) -> (u64, u64, u64, u64) {
    let (mut valid, mut shared, mut locked, mut large) = (0, 0, 0, 0);
    for f in flags {
        if f & 1 != 0 {
            valid += 1;
            if f & (1 << 15) != 0 {
                shared += 1;
            }
            if f & (1 << 22) != 0 {
                locked += 1;
            }
            if f & (1 << 23) != 0 {
                large += 1;
            }
        }
    }
    (valid, shared, locked, large)
}

fn asked_on(v: Option<&str>) -> bool {
    v.is_some_and(|v| v.trim() == "1")
}

struct State {
    sites: Sites,
    regions: Regions,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicU32 = AtomicU32::new(0);
static REFUSED: AtomicU32 = AtomicU32::new(0);
/// Counted calls that found the table busy on their own thread (skipped).
static NESTED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Set while this thread counts a call or writes the report: its own
    /// calls then pass uncounted (no re-entry, no lock taken twice).
    static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Holds [`BUSY`] for this thread; `None` if it was held already.
struct Busy;

/// Whether this thread's TLS block is there (a thread being made or ended
/// by the loader can reach a hook before it is, or after it is gone).
#[cfg(all(windows, target_arch = "x86_64"))]
fn tls_ready() -> bool {
    let p: usize;
    // SAFETY: reads the TEB's ThreadLocalStoragePointer (gs:[0x58]).
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) p, options(nostack, readonly, preserves_flags)) };
    p != 0
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn tls_ready() -> bool {
    true
}

impl Busy {
    fn take() -> Option<Busy> {
        if !tls_ready() {
            return None;
        }
        match BUSY.try_with(|b| b.replace(true)) {
            Ok(false) => Some(Busy),
            _ => None,
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let _ = BUSY.try_with(|b| b.set(false));
    }
}

/// `LARP_DIAG_MEM=1`: patch the calls, once, at start. Anything else: nothing.
pub fn install_from_env() {
    if !asked_on(std::env::var("LARP_DIAG_MEM").ok().as_deref()) {
        return;
    }
    if !install() {
        return;
    }
    // Before the log exists: one line on stderr says what is patched.
    eprintln!(
        "larp_gpu::memsites: LARP_DIAG_MEM=1, hooks installed [{}] refused [{}]",
        calls_named(INSTALLED.load(Relaxed) as u8),
        calls_named(REFUSED.load(Relaxed) as u8)
    );
    crate::memtags::start();
}

/// Makes the tables and patches the calls; `false` if done already.
fn install() -> bool {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    ONCE.call_once(|| {
        let _ = STATE.set(Mutex::new(State { sites: Sites::new(SITE_SLOTS), regions: Regions::new(REGION_SLOTS) }));
        #[cfg(all(windows, target_arch = "x86_64"))]
        hook::install();
        ON.store(true, Relaxed);
        first = true;
    });
    first
}

/// Whether the diagnostics are on.
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// One counted call, from a hook, after it succeeded.
#[cfg(all(windows, target_arch = "x86_64"))]
#[inline(never)]
fn note(call: Call, what: u8, base: usize, len: usize, kind: u32, protect: u32) {
    if len < MIN {
        return;
    }
    let Some(_busy) = Busy::take() else {
        NESTED.fetch_add(1, Relaxed);
        return;
    };
    let Some(state) = STATE.get() else { return };
    let mut frames = [0usize; FRAMES];
    // SAFETY: fills at most FRAMES entries of our array.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
            0,
            FRAMES as u32,
            frames.as_mut_ptr().cast(),
            std::ptr::null_mut(),
        )
    } as usize;
    let frames = &frames[..n.min(FRAMES)];
    let (site, via, api) = choose(frames, hook::ours, hook::system, hook::module_of, hook::own());
    let e = Event { site, via, api, call: call as u8, what, base, len, kind, protect };
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    let slot = s.sites.add(&e);
    if what & (RESERVE | MAP | LOCK) != 0
        && let Some(slot) = slot
    {
        s.regions.put(base, len, slot);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod hook {
    //! The patching and the hooks.

    use super::{Call, COMMIT, LOCK, MAP, RESERVE, SECTION, note};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::{Relaxed, SeqCst}};
    use windows_sys::Win32::System::Diagnostics::Debug::{FlushInstructionCache, RtlLookupFunctionEntry};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT as MC, MEM_IMAGE, MEM_RESERVE as MR, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ,
        PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect, VirtualQuery,
    };
    use windows_sys::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessId};

    const N: usize = super::CALLS.len();
    /// Our stubs that make the original calls.
    static ORIG: [AtomicUsize; N] = [const { AtomicUsize::new(0) }; N];
    /// ntdll, kernelbase, kernel32: [start, end).
    static SYS: [(AtomicUsize, AtomicUsize); 3] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 3];
    /// Our hooks' and `note`'s code: [start, end).
    static OURS: [(AtomicUsize, AtomicUsize); N + 1] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; N + 1];
    static OWN: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn own() -> usize {
        OWN.load(Relaxed)
    }

    pub(super) fn system(a: usize) -> bool {
        SYS.iter().any(|(lo, hi)| a >= lo.load(Relaxed) && a < hi.load(Relaxed))
    }

    pub(super) fn ours(a: usize) -> bool {
        OURS.iter().any(|(lo, hi)| a >= lo.load(Relaxed) && a < hi.load(Relaxed))
    }

    pub(super) fn module_of(a: usize) -> usize {
        let mut base = std::ptr::null_mut();
        // SAFETY: looks the address up in the loader's module list only.
        unsafe { windows_sys::Win32::System::Diagnostics::Debug::RtlPcToFileHeader(a as *const c_void, &mut base) };
        base as usize
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn module(name: &str, load: bool) -> usize {
        let w = wide(name);
        // SAFETY: a NUL-terminated name.
        let mut h = unsafe { GetModuleHandleW(w.as_ptr()) } as usize;
        if h == 0 && load {
            // SAFETY: a system DLL the graphics stack loads anyway.
            h = unsafe { LoadLibraryW(w.as_ptr()) } as usize;
        }
        h
    }

    fn range(h: usize) -> (usize, usize) {
        let mut mi = MODULEINFO { lpBaseOfDll: std::ptr::null_mut(), SizeOfImage: 0, EntryPoint: std::ptr::null_mut() };
        // SAFETY: our own process and a loaded module.
        let ok = unsafe { K32GetModuleInformation(GetCurrentProcess(), h as _, &mut mi, size_of::<MODULEINFO>() as u32) } != 0;
        if ok { (h, h + mi.SizeOfImage as usize) } else { (h, h + 1) }
    }

    /// The code of the function holding `pc`, by its unwind entry.
    fn function(pc: usize) -> (usize, usize) {
        let mut image = 0u64;
        // SAFETY: a lookup of our own code's unwind table.
        let f = unsafe { RtlLookupFunctionEntry(pc as u64, &mut image, std::ptr::null_mut()) };
        if f.is_null() {
            return (pc, pc + 1);
        }
        // SAFETY: the entry the lookup returned.
        let f = unsafe { &*f };
        (image as usize + f.BeginAddress as usize, image as usize + f.EndAddress as usize)
    }

    /// A page of relays (an absolute jump to each hook) and our stubs,
    /// within ±1.5 GiB of `near`, so a 32-bit jump from the module reaches it.
    fn page_near(near: usize) -> usize {
        const STEP: usize = 1 << 16;
        let span: usize = 3 << 29;
        let mut d = STEP * 16;
        while d < span {
            for at in [near.wrapping_sub(d), near.wrapping_add(d)] {
                // SAFETY: asks for a fresh page at a free address, or fails.
                let p = unsafe { VirtualAlloc(at as *const c_void, 4096, MC | MR, PAGE_READWRITE) } as usize;
                if p != 0 {
                    return p;
                }
            }
            d += STEP;
        }
        0
    }

    /// The stub's 24 bytes, if it is the known shape: `mov r10, rcx; mov
    /// eax, n; test byte [0x7ffe0308], 1; jne +3; syscall; ret; int 2e;
    /// ret`, 8-aligned. All of it is position-independent, so a copy of it
    /// makes the original call (by `syscall` or `int 2e`, as the system says).
    fn known(stub: usize) -> Option<[u8; 24]> {
        if stub == 0 || stub % 8 != 0 {
            return None;
        }
        let mut b = [0u8; 24];
        // SAFETY: reads 24 bytes of a loaded module's exported code.
        unsafe { std::ptr::copy_nonoverlapping(stub as *const u8, b.as_mut_ptr(), 24) };
        let head = b[..4] == [0x4C, 0x8B, 0xD1, 0xB8];
        let test = b[8..16] == [0xF6, 0x04, 0x25, 0x08, 0x03, 0xFE, 0x7F, 0x01];
        let tail = b[16..24] == [0x75, 0x03, 0x0F, 0x05, 0xC3, 0xCD, 0x2E, 0xC3];
        (head && test && tail).then_some(b)
    }

    pub(super) fn install() {
        let ntdll = module("ntdll.dll", false);
        let win32u = module("win32u.dll", true);
        for (i, name) in ["ntdll.dll", "kernelbase.dll", "kernel32.dll"].iter().enumerate() {
            let h = module(name, false);
            if h != 0 {
                let (lo, hi) = range(h);
                SYS[i].0.store(lo, Relaxed);
                SYS[i].1.store(hi, Relaxed);
            }
        }
        // SAFETY: the process's own module.
        OWN.store(unsafe { GetModuleHandleW(std::ptr::null()) } as usize, Relaxed);
        let hooks: [(usize, &[u8], usize); N] = [
            (ntdll, b"NtAllocateVirtualMemory\0", alloc as *const () as usize),
            (ntdll, b"NtAllocateVirtualMemoryEx\0", alloc_ex as *const () as usize),
            (ntdll, b"NtMapViewOfSection\0", map as *const () as usize),
            (ntdll, b"NtMapViewOfSectionEx\0", map_ex as *const () as usize),
            (ntdll, b"NtCreateSection\0", section as *const () as usize),
            (ntdll, b"NtCreateSectionEx\0", section_ex as *const () as usize),
            (win32u, b"NtGdiDdDDILock2\0", lock2 as *const () as usize),
        ];
        for (i, h) in hooks.iter().enumerate() {
            let (lo, hi) = function(h.2);
            OURS[i].0.store(lo, Relaxed);
            OURS[i].1.store(hi, Relaxed);
        }
        let (lo, hi) = function(note as *const () as usize);
        OURS[N].0.store(lo, Relaxed);
        OURS[N].1.store(hi, Relaxed);
        // Pass 1: every relay and copied stub is written and its page made
        // executable (one page per module) before any stub is patched; no
        // page's protection changes once a hook can reach it.
        let mut plan: [(usize, usize, usize); N] = [(0, 0, 0); N]; // (stub, relay, orig)
        let mut code: [[u8; 24]; N] = [[0; 24]; N];
        let mut pages: [(usize, usize); 2] = [(0, 0); 2];
        for (i, &(m, name, _)) in hooks.iter().enumerate() {
            if m == 0 {
                continue;
            }
            // SAFETY: a NUL-terminated name in a loaded module.
            let stub = unsafe { GetProcAddress(m as _, name.as_ptr()) }.map_or(0, |f| f as usize);
            let Some(c) = known(stub) else { continue };
            let k = usize::from(m != ntdll);
            if pages[k].0 != m {
                pages[k] = (m, page_near(m));
            }
            let page = pages[k].1;
            if page == 0 {
                continue;
            }
            let relay = page + i * 16;
            let rel = relay as i64 - (stub as i64 + 8 + 5);
            if rel < i32::MIN as i64 || rel > i32::MAX as i64 {
                continue;
            }
            plan[i] = (stub, relay, page + 0x200 + i * 32);
            code[i] = c;
        }
        for (i, &(_, _, hook)) in hooks.iter().enumerate() {
            let (stub, relay, orig) = plan[i];
            if stub == 0 {
                continue;
            }
            // SAFETY: our own fresh pages (read-write, not yet reachable).
            unsafe {
                let r = relay as *mut u8;
                // jmp [rip+0]; dq hook
                std::ptr::copy_nonoverlapping([0xFFu8, 0x25, 0, 0, 0, 0].as_ptr(), r, 6);
                std::ptr::copy_nonoverlapping((hook as u64).to_le_bytes().as_ptr(), r.add(6), 8);
                // The original stub, copied whole.
                std::ptr::copy_nonoverlapping(code[i].as_ptr(), orig as *mut u8, 24);
            }
            ORIG[i].store(orig, SeqCst);
        }
        let mut ready = [false; 2];
        for (k, &(m, page)) in pages.iter().enumerate() {
            if m == 0 || page == 0 {
                continue;
            }
            let mut old = 0;
            // SAFETY: our own page, made read-execute for good.
            unsafe {
                ready[k] = VirtualProtect(page as *const c_void, 4096, PAGE_EXECUTE_READ, &mut old) != 0;
                FlushInstructionCache(GetCurrentProcess(), page as *const c_void, 4096);
            }
        }
        // Pass 2: the stubs. Each one's `test` (bytes 8..16, one aligned
        // qword, an instruction boundary for every thread) becomes `jmp
        // rel32; nop3`: a thread before it has set r10 and eax and jumps;
        // one past it finishes the original call.
        for (i, &(m, _, _)) in hooks.iter().enumerate() {
            let (stub, relay, _) = plan[i];
            if stub == 0 || !ready[usize::from(m != ntdll)] {
                super::REFUSED.fetch_or(1 << i, Relaxed);
                continue;
            }
            let rel = (relay as i64 - (stub as i64 + 8 + 5)) as i32;
            let r = rel.to_le_bytes();
            let word = u64::from_le_bytes([0xE9, r[0], r[1], r[2], r[3], 0x0F, 0x1F, 0x00]);
            let mut old = 0;
            // SAFETY: the stub's code, made writable (and still executable) for the store and put back.
            unsafe {
                let at = (stub + 8) as *const c_void;
                if VirtualProtect(at, 8, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                    super::REFUSED.fetch_or(1 << i, Relaxed);
                    continue;
                }
                (*((stub + 8) as *const AtomicU64)).store(word, SeqCst);
                VirtualProtect(at, 8, old, &mut old);
                FlushInstructionCache(GetCurrentProcess(), at, 8);
            }
            super::INSTALLED.fetch_or(1 << i, Relaxed);
        }
    }

    fn this_process(p: isize) -> bool {
        // SAFETY: a process handle the caller gave the system call.
        p == -1 || unsafe { GetProcessId(p as _) == GetCurrentProcessId() }
    }

    fn orig<F: Copy>(i: Call) -> F {
        let p = ORIG[i as usize].load(Relaxed);
        // SAFETY: set before the hook was patched in; `F` is the call's type.
        unsafe { std::mem::transmute_copy(&p) }
    }

    type Alloc = unsafe extern "system" fn(isize, *mut *mut c_void, usize, *mut usize, u32, u32) -> i32;
    type AllocEx = unsafe extern "system" fn(isize, *mut *mut c_void, *mut usize, u32, u32, *mut c_void, u32) -> i32;
    type Map = unsafe extern "system" fn(isize, isize, *mut *mut c_void, usize, usize, *mut i64, *mut usize, u32, u32, u32) -> i32;
    type MapEx = unsafe extern "system" fn(isize, isize, *mut *mut c_void, *mut i64, *mut usize, u32, u32, *mut c_void, u32) -> i32;
    type Section = unsafe extern "system" fn(*mut isize, u32, *mut c_void, *mut i64, u32, u32, isize) -> i32;
    type SectionEx = unsafe extern "system" fn(*mut isize, u32, *mut c_void, *mut i64, u32, u32, isize, *mut c_void, u32) -> i32;
    type Lock2 = unsafe extern "system" fn(*mut Lock2Args) -> i32;

    #[repr(C)]
    pub(super) struct Lock2Args {
        device: u32,
        allocation: u32,
        flags: u32,
        data: *mut c_void,
    }

    /// What an allocation call did, by its type and whether a base was asked.
    fn what(kind: u32, asked: usize) -> u8 {
        let mut w = 0;
        if kind & MR != 0 || (kind & MC != 0 && asked == 0) {
            w |= RESERVE;
        }
        if kind & MC != 0 {
            w |= COMMIT;
        }
        w
    }

    /// SAFETY: `p` is the caller's pointer the call wrote through, or null.
    unsafe fn read<T: Copy + Default>(p: *const T) -> T {
        if p.is_null() { T::default() } else { unsafe { p.read_unaligned() } }
    }

    unsafe extern "system" fn alloc(p: isize, base: *mut *mut c_void, zero: usize, size: *mut usize, kind: u32, prot: u32) -> i32 {
        // SAFETY: the caller's in/out base, read before the call as the system reads it.
        let asked = unsafe { read(base as *const usize) };
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<Alloc>(Call::Alloc)(p, base, zero, size, kind, prot) };
        if st >= 0 && kind & (MC | MR) != 0 {
            // SAFETY: written by the successful call.
            let (b, n) = unsafe { (read(base as *const usize), read(size as *const usize)) };
            if n >= super::MIN && this_process(p) {
                note(Call::Alloc, what(kind, asked), b, n, kind, prot);
            }
        }
        st
    }

    unsafe extern "system" fn alloc_ex(p: isize, base: *mut *mut c_void, size: *mut usize, kind: u32, prot: u32, ext: *mut c_void, count: u32) -> i32 {
        // SAFETY: as `alloc`.
        let asked = unsafe { read(base as *const usize) };
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<AllocEx>(Call::AllocEx)(p, base, size, kind, prot, ext, count) };
        if st >= 0 && kind & (MC | MR) != 0 {
            // SAFETY: written by the successful call.
            let (b, n) = unsafe { (read(base as *const usize), read(size as *const usize)) };
            if n >= super::MIN && this_process(p) {
                note(Call::AllocEx, what(kind, asked), b, n, kind, prot);
            }
        }
        st
    }

    /// A view mapped: counted unless it is an image (a module's load).
    fn mapped(call: Call, p: isize, b: usize, n: usize, kind: u32, prot: u32) {
        if n < super::MIN || !this_process(p) {
            return;
        }
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a query of our own address space.
        let ok = unsafe { VirtualQuery(b as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
        if ok && info.Type == MEM_IMAGE {
            return;
        }
        note(call, MAP, b, n, kind, prot);
    }

    unsafe extern "system" fn map(
        s: isize, p: isize, base: *mut *mut c_void, zero: usize, commit: usize, off: *mut i64, view: *mut usize, inherit: u32, kind: u32, prot: u32,
    ) -> i32 {
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<Map>(Call::Map)(s, p, base, zero, commit, off, view, inherit, kind, prot) };
        if st >= 0 {
            // SAFETY: written by the successful call.
            let (b, n) = unsafe { (read(base as *const usize), read(view as *const usize)) };
            mapped(Call::Map, p, b, n, kind, prot);
        }
        st
    }

    unsafe extern "system" fn map_ex(
        s: isize, p: isize, base: *mut *mut c_void, off: *mut i64, view: *mut usize, kind: u32, prot: u32, ext: *mut c_void, count: u32,
    ) -> i32 {
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<MapEx>(Call::MapEx)(s, p, base, off, view, kind, prot, ext, count) };
        if st >= 0 {
            // SAFETY: written by the successful call.
            let (b, n) = unsafe { (read(base as *const usize), read(view as *const usize)) };
            mapped(Call::MapEx, p, b, n, kind, prot);
        }
        st
    }

    /// A page-file section (no file) is charged when made, unless SEC_RESERVE.
    fn made(call: Call, size: *mut i64, attrs: u32, prot: u32, file: isize) {
        const SEC_RESERVE: u32 = 0x0400_0000;
        if file != 0 {
            return;
        }
        // SAFETY: the caller's size, read after the successful call.
        let n = unsafe { read(size as *const i64) }.max(0) as usize;
        let w = if attrs & SEC_RESERVE != 0 { SECTION } else { SECTION | COMMIT };
        note(call, w, 0, n, attrs, prot);
    }

    unsafe extern "system" fn section(h: *mut isize, access: u32, oa: *mut c_void, size: *mut i64, prot: u32, attrs: u32, file: isize) -> i32 {
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<Section>(Call::Section)(h, access, oa, size, prot, attrs, file) };
        if st >= 0 {
            made(Call::Section, size, attrs, prot, file);
        }
        st
    }

    unsafe extern "system" fn section_ex(
        h: *mut isize, access: u32, oa: *mut c_void, size: *mut i64, prot: u32, attrs: u32, file: isize, ext: *mut c_void, count: u32,
    ) -> i32 {
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<SectionEx>(Call::SectionEx)(h, access, oa, size, prot, attrs, file, ext, count) };
        if st >= 0 {
            made(Call::SectionEx, size, attrs, prot, file);
        }
        st
    }

    unsafe extern "system" fn lock2(args: *mut Lock2Args) -> i32 {
        // SAFETY: the original call, as asked.
        let st = unsafe { orig::<Lock2>(Call::Lock2)(args) };
        if st >= 0 && !args.is_null() {
            // SAFETY: the caller's argument block, filled by the call.
            let data = unsafe { (*args).data } as usize;
            if data != 0 {
                let mut info = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: a query of our own address space.
                let ok = unsafe { VirtualQuery(data as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
                if ok {
                    let base = info.AllocationBase as usize;
                    let n = info.BaseAddress as usize + info.RegionSize - base;
                    note(Call::Lock2, LOCK, base, n, info.Type, info.Protect);
                }
            }
        }
        st
    }
}

// ---------------------------------------------------------------- report

/// One allocation of the address space: base, reserved, committed, type, protection.
#[derive(Debug, Clone, Copy)]
struct Alloc {
    base: usize,
    reserved: usize,
    committed: usize,
    kind: u32,
    protect: u32,
}

#[cfg(windows)]
fn walk() -> Vec<Alloc> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_FREE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut out: Vec<Alloc> = Vec::with_capacity(1 << 15);
    let mut at = 0x10000usize;
    while at < 0x7fff_ffff_0000 {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: queries our own address space.
        if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let len = info.RegionSize;
        if info.State != MEM_FREE {
            let base = info.AllocationBase as usize;
            let committed = if info.State == MEM_COMMIT { len } else { 0 };
            match out.last_mut() {
                Some(a) if a.base == base => {
                    a.reserved += len;
                    a.committed += committed;
                }
                _ => out.push(Alloc { base, reserved: len, committed, kind: info.Type, protect: info.AllocationProtect }),
            }
        }
        let next = (info.BaseAddress as usize).saturating_add(len);
        if len == 0 || next <= at {
            break;
        }
        at = next;
    }
    out
}

/// The pages of an allocation in the working set: (committed, valid, shared, locked, large) in pages.
#[cfg(windows)]
fn resident(a: &Alloc, buf: &mut [[usize; 2]]) -> (u64, u64, u64, u64, u64) {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, VirtualQuery};
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut t = (0, 0, 0, 0, 0);
    let mut at = a.base;
    let end = a.base + a.reserved;
    while at < end {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: queries our own address space.
        if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        if info.AllocationBase as usize != a.base {
            break;
        }
        let start = info.BaseAddress as usize;
        let stop = (start + info.RegionSize).min(end);
        if info.State == MEM_COMMIT {
            let mut p = start;
            while p < stop {
                let n = ((stop - p) >> 12).min(buf.len());
                for (k, e) in buf[..n].iter_mut().enumerate() {
                    *e = [p + (k << 12), 0];
                }
                // SAFETY: n entries of {address, flags}, the layout QueryWorkingSetEx reads and fills.
                let ok = unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), buf.as_mut_ptr().cast(), (n * 16) as u32) } != 0;
                t.0 += n as u64;
                if ok {
                    let (v, s, l, g) = ws_count(buf[..n].iter().map(|e| e[1]));
                    t.1 += v;
                    t.2 += s;
                    t.3 += l;
                    t.4 += g;
                }
                p += n << 12;
            }
        }
        if stop <= at {
            break;
        }
        at = stop;
    }
    t
}

/// "module+0xoffset", or the bare address outside any module.
#[cfg(windows)]
fn name(a: usize, cache: &mut std::collections::HashMap<usize, String>) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
    };
    if a == 0 {
        return "-".into();
    }
    let mut h = std::ptr::null_mut();
    // SAFETY: looks up the module holding an address, without a reference.
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            a as *const u16,
            &mut h,
        )
    } != 0;
    if !ok || h.is_null() {
        return format!("{a:#x}");
    }
    let base = h as usize;
    let m = cache.entry(base).or_insert_with(|| {
        let mut buf = [0u16; 520];
        // SAFETY: a loaded module, into our buffer.
        let n = unsafe { GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let full = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        full.rsplit(['\\', '/']).next().unwrap_or("?").to_owned()
    });
    format!("{m}+{:#x}", a - base)
}

fn calls_named(how: u8) -> String {
    CALLS.iter().enumerate().filter(|(i, _)| how & (1 << i) != 0).map(|(_, n)| *n).collect::<Vec<_>>().join("|")
}

/// The report: process and system, the top sites, the top committed
/// allocations with their pages. On the `memtags` thread.
pub(crate) fn report(why: &str) {
    if !on() {
        return;
    }
    #[cfg(windows)]
    report_now(why);
}

#[cfg(windows)]
fn report_now(why: &str) {
    use windows_sys::Win32::System::Memory::{MEM_MAPPED, MEM_PRIVATE};
    let Some(_busy) = Busy::take() else { return };
    let Some(state) = STATE.get() else { return };
    let started = std::time::Instant::now();
    let installed = INSTALLED.load(Relaxed);
    let refused = REFUSED.load(Relaxed);
    tracing::info!(
        installed = calls_named(installed as u8),
        refused = calls_named(refused as u8),
        nested_skipped = NESTED.load(Relaxed),
        min_mb = MIN as u64 / MB,
        why,
        "memsites: hooks"
    );
    process_lines(why);

    let upto = state.lock().unwrap_or_else(|e| e.into_inner()).regions.stamp;
    let allocs = walk();
    let is_alloc = |b: usize| allocs.binary_search_by_key(&b, |a| a.base).is_ok();
    // Copied out under the lock into room made before it: nothing is
    // allocated while it is held.
    let mut sites: Vec<(u32, Site)> = Vec::with_capacity(SITE_SLOTS.next_power_of_two());
    let mut regs: Vec<Reg> = Vec::with_capacity(REGION_SLOTS.next_power_of_two());
    let (overflow, lost, live_regions) = {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        s.regions.prune(upto, is_alloc);
        sites.extend(s.sites.iter().map(|(i, x)| (i, *x)));
        regs.extend(s.regions.iter().copied());
        (s.sites.overflow, s.regions.lost, s.regions.live())
    };
    regs.sort_by_key(|r| r.base);
    let by_base = |b: usize| allocs.binary_search_by_key(&b, |a| a.base).ok().map(|i| allocs[i]);
    // What each site holds now.
    let mut live: std::collections::HashMap<u32, (u64, u64, u64)> = std::collections::HashMap::new();
    for r in &regs {
        if let Some(a) = by_base(r.base) {
            let e = live.entry(r.site).or_default();
            e.0 += 1;
            e.1 += a.reserved as u64;
            e.2 += a.committed as u64;
        }
    }
    let mut ranked: Vec<(Site, u64, u64, u64)> = sites
        .iter()
        .map(|(i, s)| {
            let l = live.get(i).copied().unwrap_or_default();
            (*s, l.0, l.1, l.2)
        })
        .collect();
    rank(&mut ranked);
    let mut names = std::collections::HashMap::new();
    for (n, (s, count, res, com)) in ranked.iter().take(TOP_SITES).enumerate() {
        tracing::info!(
            rank = n + 1,
            site = name(s.site, &mut names),
            via = name(s.via, &mut names),
            api = name(s.api, &mut names),
            live_allocs = count,
            live_reserved_mb = res / MB,
            live_committed_mb = com / MB,
            calls = s.calls,
            asked_reserve_mb = s.reserved / MB,
            asked_commit_mb = s.committed / MB,
            mapped_mb = s.mapped / MB,
            section_mb = s.sections / MB,
            locked_mb = s.locked / MB,
            kinds = format_args!("{:#x}", s.kinds),
            protects = format_args!("{:#x}", s.protects),
            how = calls_named(s.how),
            why,
            "memsites: site"
        );
    }
    if overflow.calls > 0 || lost > 0 {
        tracing::info!(
            overflow_calls = overflow.calls,
            overflow_commit_mb = overflow.committed / MB,
            overflow_reserve_mb = overflow.reserved / MB,
            regions_lost = lost,
            why,
            "memsites: not kept (tables full)"
        );
    }
    // The address space by type, and what no counted call made.
    let (mut priv_c, mut map_c, mut seen_c, mut unseen_c, mut unseen_n) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let known = |b: usize| regs.binary_search_by_key(&b, |r| r.base).is_ok();
    for a in &allocs {
        if a.kind == MEM_PRIVATE {
            priv_c += a.committed as u64;
        } else if a.kind == MEM_MAPPED {
            map_c += a.committed as u64;
        } else {
            continue;
        }
        if a.committed as u64 >= MB as u64 {
            if known(a.base) {
                seen_c += a.committed as u64;
            } else {
                unseen_c += a.committed as u64;
                unseen_n += 1;
            }
        }
    }
    tracing::info!(
        private_committed_mb = priv_c / MB,
        mapped_committed_mb = map_c / MB,
        from_counted_calls_mb = seen_c / MB,
        from_no_counted_call_mb = unseen_c / MB,
        from_no_counted_call_allocs = unseen_n,
        site_entries = live_regions,
        why,
        "memsites: address space (allocations of 1 MiB committed and more)"
    );
    // The largest committed private allocations, their pages.
    let mut top: Vec<Alloc> = allocs.iter().copied().filter(|a| a.kind == MEM_PRIVATE).collect();
    top.sort_by_key(|a| std::cmp::Reverse(a.committed));
    let mut buf = vec![[0usize; 2]; 1 << 14];
    for (n, a) in top.iter().take(TOP_REGIONS).enumerate() {
        let (pages, valid, shared, locked, large) = resident(a, &mut buf);
        let site = regs
            .binary_search_by_key(&a.base, |r| r.base)
            .ok()
            .and_then(|i| sites.iter().find(|(k, _)| *k == regs[i].site).map(|(_, s)| (s.site, s.via)));
        let label = crate::memtags::label_of(a.base, a.reserved);
        tracing::info!(
            rank = n + 1,
            base = format_args!("{:#x}", a.base),
            reserved_mb = a.reserved as u64 / MB,
            committed_mb = a.committed as u64 / MB,
            resident_mb = valid * 4096 / MB,
            not_resident_mb = (pages - valid) * 4096 / MB,
            shared_mb = shared * 4096 / MB,
            locked_mb = locked * 4096 / MB,
            large_page_mb = large * 4096 / MB,
            protect = format_args!("{:#x}", a.protect),
            site = site.map_or_else(|| "no counted call".to_owned(), |s| name(s.0, &mut names)),
            via = site.map_or_else(|| "-".to_owned(), |s| name(s.1, &mut names)),
            label = label.as_deref().unwrap_or("-"),
            why,
            "memsites: region"
        );
    }
    tracing::info!(report_ms = started.elapsed().as_millis() as u64, why, "memsites: done");
}

#[cfg(windows)]
fn process_lines(why: &str) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: plain data.
    let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    // SAFETY: our own process into our struct of the size given.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) } != 0;
    // SAFETY: plain data.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: into our struct of the size given.
    let ok2 = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    tracing::info!(
        private_mb = if ok { c.PrivateUsage as u64 / MB } else { 0 },
        working_set_mb = if ok { c.WorkingSetSize as u64 / MB } else { 0 },
        private_working_set_mb = if ok { c.PrivateWorkingSetSize as u64 / MB } else { 0 },
        page_faults = if ok { c.PageFaultCount } else { 0 },
        system_commit_used_mb = if ok2 { (m.ullTotalPageFile - m.ullAvailPageFile) / MB } else { 0 },
        system_commit_limit_mb = if ok2 { m.ullTotalPageFile / MB } else { 0 },
        physical_available_mb = if ok2 { m.ullAvailPhys / MB } else { 0 },
        physical_total_mb = if ok2 { m.ullTotalPhys / MB } else { 0 },
        why,
        "memsites: process"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(site: usize, via: usize, what: u8, len: usize) -> Event {
        Event { site, via, api: 7, call: Call::Alloc as u8, what, base: 0x1000_0000, len, kind: 0x3000, protect: 4 }
    }

    #[test]
    fn the_diagnostics_are_off_unless_asked() {
        assert!(!asked_on(None));
        assert!(!asked_on(Some("0")));
        assert!(!asked_on(Some("")));
        assert!(asked_on(Some("1")));
        assert!(asked_on(Some(" 1 ")));
    }

    /// The real hooks, in this test process: a 4 MiB commit and a 2 MiB
    /// page-file view are counted at this function (larp_gpu's test exe),
    /// a 64 KiB one is not, and the report runs over them.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_hooks_count_a_big_allocation_and_a_mapping_at_their_site() {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MapViewOfFile, PAGE_READWRITE,
            UnmapViewOfFile, VirtualAlloc, VirtualFree,
        };
        install();
        let all = (1u32 << CALLS.len()) - 1;
        assert_eq!(INSTALLED.load(Relaxed), all, "refused: {}", calls_named(REFUSED.load(Relaxed) as u8));
        // SAFETY: fresh memory and a fresh page-file section of our own, released below.
        let (big, small, section, view) = unsafe {
            let big = VirtualAlloc(std::ptr::null(), 4 << 20, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            let small = VirtualAlloc(std::ptr::null(), 64 << 10, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            let section = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, 2 << 20, std::ptr::null());
            let view = MapViewOfFile(section, FILE_MAP_ALL_ACCESS, 0, 0, 0).Value as usize;
            (big, small, section, view)
        };
        assert!(big != 0 && small != 0 && view != 0);
        let own = hook::own();
        {
            let s = STATE.get().unwrap().lock().unwrap_or_else(|e| e.into_inner());
            let r = s.regions.get(big).expect("the 4 MiB allocation is noted");
            let site = *s.sites.get(r.site).unwrap();
            assert!(site.committed >= 4 << 20 && site.reserved >= 4 << 20, "{site:?}");
            assert_eq!(hook::module_of(site.site), own, "the site is in this exe: {site:?}");
            assert!(s.regions.get(small).is_none(), "under 1 MiB: not counted");
            let v = s.regions.get(view).expect("the 2 MiB view is noted");
            let vs = *s.sites.get(v.site).unwrap();
            assert!(vs.mapped >= 2 << 20 && vs.how & (1 << Call::Map as u8 | 1 << Call::MapEx as u8) != 0, "{vs:?}");
            assert_eq!(hook::module_of(vs.site), own, "{vs:?}");
            assert!(s.sites.iter().any(|(_, x)| x.sections >= 2 << 20), "the page-file section is counted");
        }
        report("test");
        // SAFETY: what we made above.
        unsafe {
            UnmapViewOfFile(windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS { Value: view as *mut _ });
            CloseHandle(section);
            VirtualFree(big as *mut _, 0, MEM_RELEASE);
            VirtualFree(small as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn a_site_and_caller_add_up_and_another_caller_is_its_own_line() {
        let mut s = Sites::new(64);
        let a = s.add(&ev(0x100, 0x200, RESERVE | COMMIT, 4 << 20)).unwrap();
        let b = s.add(&ev(0x100, 0x200, COMMIT, 2 << 20)).unwrap();
        let c = s.add(&Event { call: Call::Map as u8, ..ev(0x100, 0x300, MAP, 8 << 20) }).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        let x = s.get(a).unwrap();
        assert_eq!((x.calls, x.reserved, x.committed, x.mapped), (2, 4 << 20, 6 << 20, 0));
        assert_eq!((x.site, x.via, x.api), (0x100, 0x200, 7));
        assert_eq!(x.how, 1 << Call::Alloc as u8);
        let y = s.get(c).unwrap();
        assert_eq!((y.calls, y.mapped, y.how), (1, 8 << 20, 1 << Call::Map as u8));
        assert_eq!(s.iter().count(), 2);
        assert_eq!(s.overflow.calls, 0);
    }

    #[test]
    fn a_full_site_table_sends_new_sites_to_the_overflow_and_keeps_counting_old_ones() {
        let mut s = Sites::new(8); // room for 7 keys (under 7/8 of 8)
        for k in 0..7 {
            assert!(s.add(&ev(0x1000 + k, 1, COMMIT, MIN)).is_some());
        }
        assert!(s.add(&ev(0x9999, 1, COMMIT, 3 << 20)).is_none());
        assert_eq!((s.overflow.calls, s.overflow.committed), (1, 3 << 20));
        assert!(s.add(&ev(0x1000, 1, COMMIT, MIN)).is_some(), "a known site still adds");
        assert_eq!(s.iter().map(|(_, x)| x.calls).sum::<u64>(), 8);
    }

    #[test]
    fn the_site_is_past_our_frames_and_the_systems_and_the_caller_is_in_another_module() {
        // Modules: our exe at 0x1000-0x2000, system 0x5000-0x6000, a driver 0x8000-0x9000, d3d 0xA000-0xB000.
        let module = |a: usize| match a {
            0x1000..0x2000 => 0x1000,
            0x5000..0x6000 => 0x5000,
            0x8000..0x9000 => 0x8000,
            0xA000..0xB000 => 0xA000,
            _ => 0,
        };
        let ours = |a: usize| (0x1100..0x1200).contains(&a);
        let system = |a: usize| (0x5000..0x6000).contains(&a);
        // hook, note (ours), kernelbase, ntdll, driver, driver, d3d
        let f = [0x1150, 0x1180, 0x5010, 0x5020, 0x8010, 0x8020, 0xA010];
        assert_eq!(choose(&f, ours, system, module, 0x1000), (0x8010, 0xA010, 0x5020));
        // Our exe calls directly: the caller is the next frame, same module.
        let f = [0x1150, 0x5010, 0x1500, 0x1600, 0xA010];
        assert_eq!(choose(&f, ours, system, module, 0x1000), (0x1500, 0x1600, 0x5010));
        // A module calls the stub itself: no API frame.
        let f = [0x1150, 0x8010, 0xA010];
        assert_eq!(choose(&f, ours, system, module, 0x1000), (0x8010, 0xA010, 0));
        // All system (a thread-pool allocation): the first system frame.
        let f = [0x1150, 0x5010, 0x5020];
        assert_eq!(choose(&f, ours, system, module, 0x1000), (0x5010, 0x5020, 0));
        // Code outside any module (module 0): the caller is the first frame in a module.
        let f = [0x1150, 0x5010, 0x30000, 0x30010, 0x8010];
        assert_eq!(choose(&f, ours, system, module, 0x1000), (0x30000, 0x8010, 0x5010));
        assert_eq!(choose(&[], ours, system, module, 0x1000), (0, 0, 0));
    }

    #[test]
    fn a_base_keeps_its_latest_site_and_dead_bases_are_pruned_but_newer_ones_kept() {
        let mut r = Regions::new(16);
        r.put(0x10_0000, MIN, 1);
        r.put(0x20_0000, MIN, 2);
        r.put(0x10_0000, 2 * MIN, 3);
        assert_eq!(r.live(), 2);
        assert_eq!(r.get(0x10_0000).map(|x| (x.len, x.site)), Some((2 * MIN, 3)));
        let upto = r.stamp;
        r.put(0x30_0000, MIN, 4); // made after the walk
        // Only 0x20_0000 is still an allocation per the walk.
        r.prune(upto, |b| b == 0x20_0000);
        assert!(r.get(0x10_0000).is_none());
        assert_eq!(r.get(0x20_0000).map(|x| x.site), Some(2));
        assert_eq!(r.get(0x30_0000).map(|x| x.site), Some(4), "newer than the walk: kept");
        assert_eq!(r.live(), 2);
    }

    #[test]
    fn tombstones_are_rebuilt_and_lookups_still_find_every_live_base() {
        let mut r = Regions::new(64);
        for k in 1..=40usize {
            r.put(k << 16, MIN, k as u32);
        }
        let upto = r.stamp;
        r.prune(upto, |b| (b >> 16) % 2 == 0);
        assert_eq!(r.live(), 20);
        for k in 1..=40usize {
            assert_eq!(r.get(k << 16).is_some(), k % 2 == 0, "base {k}");
        }
        for k in 41..=60usize {
            r.put(k << 16, MIN, k as u32);
        }
        assert_eq!(r.live(), 40);
        assert_eq!(r.lost, 0);
        for k in 41..=60usize {
            assert_eq!(r.get(k << 16).map(|x| x.site), Some(k as u32));
        }
    }

    #[test]
    fn a_full_region_table_counts_what_it_lost() {
        let mut r = Regions::new(8);
        for k in 1..=10usize {
            r.put(k << 16, MIN, 0);
        }
        assert_eq!(r.live(), 6);
        assert_eq!(r.lost, 4);
    }

    #[test]
    fn sites_rank_by_what_they_hold_then_by_what_they_asked_for() {
        let s = |c: u64, r: u64| Site { calls: 1, committed: c, reserved: r, ..Site::default() };
        let mut v = vec![(s(10, 0), 0, 0, 0), (s(1, 0), 1, 4, 3), (s(50, 0), 0, 0, 0), (s(0, 900), 0, 0, 0), (s(1, 0), 1, 9, 9)];
        rank(&mut v);
        let order: Vec<(u64, u64)> = v.iter().map(|x| (x.3, x.0.committed)).collect();
        assert_eq!(order, vec![(9, 1), (3, 1), (0, 50), (0, 10), (0, 0)]);
    }

    #[test]
    fn working_set_flags_count_valid_shared_locked_and_large_pages() {
        let flags = [0usize, 1, 1 | (1 << 15), 1 | (1 << 22), 1 | (1 << 23), 1 << 15];
        assert_eq!(ws_count(flags.into_iter()), (4, 1, 1, 1));
    }
}
