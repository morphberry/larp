//! Diagnostic log for the grey-stand-in-on-a-TV hunt. Lines only: no
//! behaviour depends on anything here. Every line is `info!` under the one
//! target [`TARGET`] (`larp_gpu::standin`). Before the world (the first
//! frame of [`WORLD_DRAWS`] draws) each (address, reason) is said once, as
//! before. After it there is no dedup and no run-wide cap: every call is
//! counted by reason, lines go out at most [`RATE`] a second, and a 5 s
//! line says the counts by reason and how many lines were held back. Called
//! only from rare paths (a stand-in write, a refusal, a hold's first making
//! or its 30th renewal, a promote); the cost is a short lock.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::descriptor::View;
use crate::drops::Bucket;

/// Lines a second after the world is entered, all kinds together.
const RATE: f64 = 20.0;
/// Draws in one frame that mark the world's entry.
const WORLD_DRAWS: u64 = 500;
/// A safety bound on the dedup set before the world.
const BEFORE_CAP: usize = 8192;

static WORLD: AtomicBool = AtomicBool::new(false);
static LAST_DRAWN: AtomicU64 = AtomicU64::new(0);
static BUCKET: Bucket = Bucket::new(RATE);
/// The registry's, holds', wakes' and releases' own budget, so the busy
/// stand-in writes cannot eat their lines.
static REG_BUCKET: Bucket = Bucket::new(RATE);
/// The releases' own budget (a stand-in's end), apart from the registry's
/// and the writes': a busy stream of those cannot eat it.
static RELEASED_BUCKET: Bucket = Bucket::new(RATE);
/// The ends of holds' own budget.
static ENDED_BUCKET: Bucket = Bucket::new(RATE);
/// Slot writes that kept the real texture a slot showed instead of the
/// stand-in or a null, and host copies of untold textures filled at the
/// write, since the last 5 s line.
static KEPT_N: AtomicU64 = AtomicU64::new(0);
static FILLED_N: AtomicU64 = AtomicU64::new(0);
/// Calls counted and never said (a line for each would cost more than the
/// call): buffer views, null views of no object, views of address 0.
const COUNTED: [&str; 5] =
    ["buffer-view", "make-none-null", "registry-null-nomemory", "linger-null", "unmake-ended-null"];
static COUNTED_N: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Views that ended (the title released the object) since the last 5 s line: the slot kept its
/// texture, the slot took the stand-in or a null, a kept slot was read by a draw.
static ENDED_N: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Untold textures by (format, width, height) since the last 5 s line: fills at the write,
/// refills (title memory changed), bytes refilled; and the frames a refill pass hit its byte cap.
static UNTOLD: Mutex<BTreeMap<(u32, u64, u32), (u64, u64, u64)>> = Mutex::new(BTreeMap::new());
static UNTOLD_CAPPED: AtomicU64 = AtomicU64::new(0);
/// Since the last 5 s line: refill looks made, and the members of the set at those looks (the
/// difference is the textures no draw read, left alone).
static UNTOLD_LOOKS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static SEEN: Mutex<BTreeSet<(u64, &'static str)>> = Mutex::new(BTreeSet::new());
/// Per reason since the last 5 s line: calls, lines said.
static COUNTS: Mutex<BTreeMap<&'static str, (u64, u64)>> = Mutex::new(BTreeMap::new());
static HELD_BACK: AtomicU64 = AtomicU64::new(0);
/// Wakes of waiting slots since the last 5 s line: wakes, slots found,
/// slots asked to be remade, slots remade (still current).
static WAKES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Slots whose stand-in was logged and that have not shown a real texture
/// since: handle, to (address, frame). `OPEN_N` keeps the normal path from
/// taking the lock while it is empty.
static OPEN: Mutex<BTreeMap<u64, (u64, u64)>> = Mutex::new(BTreeMap::new());
static OPEN_N: AtomicU32 = AtomicU32::new(0);

/// At each present: the draws run on the host so far. The first frame of
/// [`WORLD_DRAWS`] or more is the world's entry.
pub(crate) fn frame_drew(drawn: u64) {
    if !crate::diag::screens() {
        return;
    }
    let before = LAST_DRAWN.swap(drawn, Relaxed);
    if !WORLD.load(Relaxed) && drawn.saturating_sub(before) >= WORLD_DRAWS && !WORLD.swap(true, Relaxed) {
        tracing::info!(target: "larp_gpu::standin", frame = crate::frame::current(), "world entered: stand-in lines are rate-limited from here ({RATE}/s), not deduped");
    }
}

/// Counts a call for (`reason`) and says whether a line for it is to be
/// written: before the world the first for (`address`, `reason`); after it
/// each, within the rate.
pub(crate) fn first(address: u64, reason: &'static str) -> bool {
    if !crate::diag::screens() {
        return false;
    }
    let say = if WORLD.load(Relaxed) {
        let say = bucket(reason).allow();
        if !say {
            HELD_BACK.fetch_add(1, Relaxed);
        }
        say
    } else {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        seen.len() < BEFORE_CAP && seen.insert((address, reason))
    };
    let mut c = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let e = c.entry(reason).or_insert((0, 0));
    e.0 += 1;
    e.1 += u64::from(say);
    say
}

/// The budget a line of `reason` is said under: the registry's, holds',
/// releases' and wakes' (`registry-*`, `held`, `released`, `wake`,
/// `remade`, `renewed`, `promote`) have their own.
fn bucket(reason: &str) -> &'static Bucket {
    if reason == "released" {
        &RELEASED_BUCKET
    } else if reason == "hold-ended" {
        &ENDED_BUCKET
    } else if reason.starts_with("registry-") || matches!(reason, "held" | "wake" | "remade" | "renewed" | "promote") {
        &REG_BUCKET
    } else {
        &BUCKET
    }
}

/// Counts a call of `reason` ([`COUNTED`]) that is never said: an atomic
/// add, no lock, no text.
pub(crate) fn counted(reason: &'static str) {
    if !crate::diag::screens() {
        return;
    }
    if let Some(i) = COUNTED.iter().position(|r| *r == reason) {
        COUNTED_N[i].fetch_add(1, Relaxed);
    }
}

/// An early slot wait ended: the entry at `address` arrived and `found`
/// slots (the first is `handle`) were waiting for it.
pub(crate) fn woke(address: u64, found: usize, handle: u64) {
    if !crate::diag::screens() {
        return;
    }
    WAKES[0].fetch_add(1, Relaxed);
    WAKES[1].fetch_add(found as u64, Relaxed);
    if first(address, "wake") {
        tracing::info!(target: "larp_gpu::standin", address = format_args!("{address:#x}"), found, handle, frame = crate::frame::current(), "early wake: waiting slots found");
    }
}

/// The drain of woken slots: `asked` came, `remade` still had the record
/// they were made from and are made again (the first is `handle`).
pub(crate) fn remade(asked: usize, remade: usize, handle: u64) {
    if !crate::diag::screens() {
        return;
    }
    WAKES[2].fetch_add(asked as u64, Relaxed);
    WAKES[3].fetch_add(remade as u64, Relaxed);
    if first(handle, "remade") {
        tracing::info!(target: "larp_gpu::standin", asked, remade, handle, frame = crate::frame::current(), "early wake: slots remade (the rest had a newer record)");
    }
}

/// A slot written while its texture waits kept the real texture it showed.
pub(crate) fn counted_kept() {
    if !crate::diag::screens() {
        return;
    }
    KEPT_N.fetch_add(1, Relaxed);
}

/// A host copy of a texture the title fills, with no statement of the title's,
/// was made at a slot's write and filled from title memory (`shape`: format, width, height of
/// the texture; `refill`: it is bound already and title memory changed; `bytes`: the memory read).
pub(crate) fn filled_untold(object: usize, shape: (u32, u64, u32), refill: bool, bytes: u64) {
    if !crate::diag::screens() {
        return;
    }
    FILLED_N.fetch_add(u64::from(!refill), Relaxed);
    {
        let mut u = UNTOLD.lock().unwrap_or_else(|e| e.into_inner());
        let e = u.entry(shape).or_insert((0, 0, 0));
        if refill {
            e.1 += 1;
            e.2 += bytes;
        } else {
            e.0 += 1;
        }
    }
    let (format, width, height) = shape;
    let reason = if refill { "refilled-untold" } else { "filled-untold" };
    if first(object as u64, reason) {
        tracing::info!(target: "larp_gpu::standin", object = format_args!("{object:#x}"), format, width, height, bytes, frame = crate::frame::current(), "untold texture: {}", if refill { "title memory changed: refilled ahead of the lists" } else { "host copy made at the write and filled from title memory; kept current while bound" });
    }
}

/// A refill pass looked at `looked` of the `bound` untold textures (the rest were not read by a draw).
pub(crate) fn untold_looked(looked: usize, bound: usize) {
    if !crate::diag::screens() {
        return;
    }
    UNTOLD_LOOKS[0].fetch_add(looked as u64, Relaxed);
    UNTOLD_LOOKS[1].fetch_add(bound as u64, Relaxed);
}

/// An untold texture's refill pass left `skipped` textures to the next frame: the frame's byte
/// cap (`bytes` of them) was reached.
pub(crate) fn untold_capped(skipped: usize, bytes: u64) {
    if !crate::diag::screens() {
        return;
    }
    UNTOLD_CAPPED.fetch_add(1, Relaxed);
    if first(0, "untold-cap") {
        tracing::info!(target: "larp_gpu::standin", skipped, bytes, frame = crate::frame::current(), "untold textures: the refill cap for a frame was reached; the rest wait for the next frame");
    }
}

/// A slot's view ended (the title released its object). `kept`: the slot keeps the texture it
/// shows (and the log says its format, size and, for an untold texture, its age in frames);
/// else it takes the stand-in or a null. `shape`: the host texture the slot shows.
pub(crate) fn ended(kept: bool, view: &View, index: u32, handle: u64, shape: Option<(u32, u64, u32)>) {
    if !crate::diag::screens() {
        return;
    }
    ENDED_N[usize::from(!kept)].fetch_add(1, Relaxed);
    let reason = if kept { "unmake-ended-kept" } else { "unmake-ended" };
    if !first(view_address(view), reason) {
        return;
    }
    let (address, what) = describe(view);
    let age = crate::texevents::untold_age(address as usize);
    tracing::info!(target: "larp_gpu::standin", index, handle, address = format_args!("{address:#x}"), shown = ?shape, age_frames = ?age, frame = crate::frame::current(), "view ended: {} ({what}); read again: said by 'unmake-ended-read' if a draw reads it", if kept { "the slot keeps its texture" } else { "the slot takes the stand-in or a null" });
}

/// A draw read a slot that kept its texture at its view's end.
pub(crate) fn ended_read(index: u32, handle: u64) {
    if !crate::diag::screens() {
        return;
    }
    ENDED_N[2].fetch_add(1, Relaxed);
    if first(handle, "unmake-ended-read") {
        tracing::info!(target: "larp_gpu::standin", index, handle, frame = crate::frame::current(), "a draw read a slot that kept its texture after its view ended");
    }
}

/// A hold of a slot ended in its flip: the slot shows the new texture now
/// (`handle`, the making's class, the submissions and frames it was held).
pub(crate) fn hold_ended(handle: u64, class: &'static str, submissions: u64, frames: u64) {
    if !crate::diag::screens() {
        return;
    }
    if !first(handle, "hold-ended") {
        return;
    }
    tracing::info!(target: "larp_gpu::standin", handle, class, submissions, frames, frame = crate::frame::current(), "hold ended: slot flipped to the new texture");
}

/// The 5 s line.
pub(crate) fn report() {
    if !crate::diag::screens() {
        return;
    }
    let counts = std::mem::take(&mut *COUNTS.lock().unwrap_or_else(|e| e.into_inner()));
    let held = HELD_BACK.swap(0, Relaxed);
    let wakes = [0, 1, 2, 3].map(|i| WAKES[i].swap(0, Relaxed));
    let counted: Vec<String> = COUNTED.iter().zip(&COUNTED_N).map(|(r, n)| format!("{r} {} (counted only)", n.swap(0, Relaxed))).collect();
    let (overdue, oldest) = crate::texevents::early_overdue();
    let (object_slots, object_oldest) = crate::descriptor::waits_overdue(60);
    let object_oldest = object_oldest.map_or_else(
        || "none".to_owned(),
        |(object, since)| format!("object {object:#x} since frame {since}"),
    );
    let (kept_n, filled_n) = (KEPT_N.swap(0, Relaxed), FILLED_N.swap(0, Relaxed));
    let ended = [0, 1, 2].map(|i| ENDED_N[i].swap(0, Relaxed));
    let (untold, capped) = (std::mem::take(&mut *UNTOLD.lock().unwrap_or_else(|e| e.into_inner())), UNTOLD_CAPPED.swap(0, Relaxed));
    let looks = [0, 1].map(|i| UNTOLD_LOOKS[i].swap(0, Relaxed));
    let mut by_refills: Vec<_> = untold.iter().collect();
    by_refills.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
    let refilled: Vec<String> = by_refills
        .iter()
        .take(6)
        .map(|((f, w, h), (fills, refills, bytes))| format!("fmt {f} {w}x{h}: {fills} filled, {refills} refilled ({} MB)", bytes >> 20))
        .collect();
    let (untold_bound, untold_bytes) = crate::texevents::untold_bound();
    let reasons: Vec<String> =
        counts.iter().map(|(r, (n, said))| format!("{r} {n} ({said} said)")).chain(counted).collect();
    let oldest = oldest.map_or_else(
        || "none".to_owned(),
        |(handle, address, since)| format!("handle {handle} at {address:#x} since frame {since}"),
    );
    tracing::info!(
        target: "larp_gpu::standin",
        world = WORLD.load(Relaxed),
        "5 s stand-in log: by reason [{}]; {held} lines held back; early wakes {} finding {} slots, {} asked and {} remade;          slots waiting over 60 frames: {overdue}, oldest {oldest}; object-waits slots waiting over 60 frames: {object_slots}, oldest {object_oldest}; waiting slots that kept their texture {kept_n}; untold copies filled at the write {filled_n}; \
         views ended: slot kept its texture {}, took the stand-in or a null {}, kept slots read by a draw {}; \
         untold textures bound {untold_bound} ({} MB), refilled {} times, looked at {} of {} (the rest read by no draw), refill cap hit in {capped} frames, by texture [{}]",
        reasons.join(", "),
        wakes[0],
        wakes[1],
        wakes[2],
        wakes[3],
        ended[0],
        ended[1],
        ended[2],
        untold_bytes >> 20,
        untold.values().map(|v| v.1).sum::<u64>(),
        looks[0],
        looks[1],
        refilled.join("; "),
    );
}

/// The view in a few words: its address (the object for an object view),
/// and "fmt F dim D WxHxMIPS array A" of the view and its description.
fn describe(view: &View) -> (u64, String) {
    match view {
        View::Placed(buffer, r, d) => {
            let address = u64::from(d[10]) | u64::from(d[11]) << 32;
            let width = u64::from(r[4]) | u64::from(r[5]) << 32;
            (
                address,
                format!(
                    "placed buffer={buffer} view fmt={} dim={} desc {width}x{}x{} array={} res dim={} fmt={}",
                    d[0],
                    d[1],
                    r[6],
                    r[7] >> 16,
                    r[7] & 0xFFFF,
                    r[0],
                    r[8]
                ),
            )
        }
        View::Shader(object, d) => (
            *object as u64,
            format!("object view fmt/dim {:?}", d.map(|d| (d[0], d[1]))),
        ),
        View::Unordered(object, _, d) => (
            *object as u64,
            format!("object unordered fmt/dim {:?}", d.map(|d| (d[0], d[1]))),
        ),
        _ => (0, "other view".to_owned()),
    }
}

/// A stand-in (or a null) is written to host slot `index` (title slot
/// `handle`, 0 if not known) of `view`, for `why`. `open`: remember the slot
/// to say when it first shows a real texture.
pub(crate) fn written(why: &'static str, extra: impl FnOnce() -> String, index: u32, handle: u64, view: &View, open: bool) {
    if !crate::diag::screens() {
        return;
    }
    // (The text is built only once the budget says yes.)
    if !first(view_address(view), why) {
        return;
    }
    let (address, what) = describe(view);
    let extra = extra();
    let frame = crate::frame::current();
    if open && handle != 0 {
        let mut o = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        if o.insert(handle, (address, frame)).is_none() {
            OPEN_N.fetch_add(1, Relaxed);
        }
    }
    tracing::info!(target: "larp_gpu::standin", why, extra = extra.as_str(), index, handle, address = format_args!("{address:#x}"), frame, "stand-in written: {what}");
}

/// Title slot `handle` was made from a real texture: if it had the stand-in,
/// one "stand-in released" line.
pub(crate) fn released(index: u32, handle: u64, view: &View) {
    if !crate::diag::screens() {
        return;
    }
    if OPEN_N.load(Relaxed) == 0 {
        return;
    }
    let taken = OPEN.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle);
    let Some((was, since)) = taken else { return };
    OPEN_N.fetch_sub(1, Relaxed);
    let address = view_address(view);
    let frame = crate::frame::current();
    if !first(address, "released") && WORLD.load(Relaxed) {
        return;
    }
    let (_, what) = describe(view);
    tracing::info!(target: "larp_gpu::standin", index, handle, address = format_args!("{address:#x}"), stand_in_address = format_args!("{was:#x}"), frame, frames = frame.saturating_sub(since), "stand-in released: {what}");
}

/// A texture, its upload layout or its view was refused at `step`.
pub(crate) fn refused(step: &'static str, address: u64, title: &[u32; 14], extra: &str) {
    if !crate::diag::screens() {
        return;
    }
    if !first(address, step) {
        return;
    }
    let width = u64::from(title[4]) | u64::from(title[5]) << 32;
    tracing::info!(
        target: "larp_gpu::standin",
        step,
        address = format_args!("{address:#x}"),
        frame = crate::frame::current(),
        "refused: {width}x{}x{} array={} fmt={} words={:?} {extra}",
        title[6],
        title[7] >> 16,
        title[7] & 0xFFFF,
        title[8],
        title
    );
}

/// A hold began on a slot that shows nothing of the registry yet (it stays on
/// what it has, the stand-in or null), or another class.
pub(crate) fn held(class: &'static str, handle: u64, view: &View, extra: impl FnOnce() -> String) {
    if !crate::diag::screens() {
        return;
    }
    let address = view_address(view);
    if !first(address, "held") {
        return;
    }
    let (_, what) = describe(view);
    let extra = extra();
    tracing::info!(target: "larp_gpu::standin", class, handle, address = format_args!("{address:#x}"), frame = crate::frame::current(), extra = extra.as_str(), "hold begun: {what}");
}

/// A hold renewed 30 times.
pub(crate) fn renewed(handle: u64, address: u64, sent: u64, finished: u64) {
    if !crate::diag::screens() {
        return;
    }
    if !first(address, "renewed") {
        return;
    }
    tracing::info!(target: "larp_gpu::standin", handle, address = format_args!("{address:#x}"), sent, finished, frame = crate::frame::current(), "held slot renewed 30x");
}

/// The detile `promote` ran for `handle`, at queue position `before`.
pub(crate) fn promoted(handle: u64, before: Option<usize>, length: usize) {
    if !crate::diag::screens() {
        return;
    }
    if !first(handle, "promote") {
        return;
    }
    tracing::info!(target: "larp_gpu::standin", handle = format_args!("{handle:#x}"), position = ?before, queue = length, "detile promote");
}

/// A slot of a texture the title fills (or that has no host copy) was
/// written while it waits for its fill notice.
pub(crate) fn waits(object: usize, handle: u64, index: u32, filled_by_title: bool, told: bool) {
    if !crate::diag::screens() {
        return;
    }
    if !first(object as u64, "waits") {
        return;
    }
    tracing::info!(target: "larp_gpu::standin", object = format_args!("{object:#x}"), handle, index, filled_by_title, told, frame = crate::frame::current(), "slot written while its texture waits for a fill notice");
}

/// The address (or object) a view names.
pub(crate) fn address_of(view: &View) -> u64 {
    view_address(view)
}

/// [`describe`]'s address, with no text built.
fn view_address(view: &View) -> u64 {
    match view {
        View::Placed(_, _, d) => u64::from(d[10]) | u64::from(d[11]) << 32,
        View::Shader(object, _) | View::Unordered(object, _, _) => *object as u64,
        _ => 0,
    }
}
