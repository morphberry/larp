//! The F10 world controls' mailbox: the menu (`settings`) asks, the hook
//! inside the title's own weather update (`apps/larp` `weather.rs`) applies
//! the request between frames, under the title's script lock, and publishes
//! what it reads back each frame. Atomics only, plus the list of weather
//! types. Nothing here acts on the title: with no request, the hook only
//! reads.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

/// No request.
pub const NONE: i32 = -1;
/// The weather back to the game's schedule.
pub const SCHEDULE: i32 = -2;

static WEATHER_REQ: AtomicI32 = AtomicI32::new(NONE);
static HOUR_REQ: AtomicI32 = AtomicI32::new(NONE);
/// -1 none, 0 run, 1 freeze.
static FREEZE_REQ: AtomicI8 = AtomicI8::new(-1);

/// The hooks are placed and the title's code is the one checked.
static AVAILABLE: AtomicBool = AtomicBool::new(false);
static FREE_ROAM: AtomicBool = AtomicBool::new(false);
/// The clock as read last (`-1`: not read yet).
static NOW_HOUR: AtomicI32 = AtomicI32::new(-1);
static NOW_MIN: AtomicI32 = AtomicI32::new(-1);
/// The type shown now (`to`), `-1` unknown.
static NOW_TYPE: AtomicI32 = AtomicI32::new(-1);
/// The type the player holds from the menu, `-1` none, and the menu's
/// type it was asked as (the schedule's subseason may show a variant).
static HELD: AtomicI32 = AtomicI32::new(-1);
static HELD_AS: AtomicI32 = AtomicI32::new(-1);
/// The clock-stop byte as read back.
static FROZEN: AtomicBool = AtomicBool::new(false);
/// The last frame the hook ran, in ms since [`epoch`] (`0`: never).
static LAST_TICK: AtomicU64 = AtomicU64::new(0);
/// The last result: which control ([`Kind`]) and what came of it ([`Outcome`]).
static LAST: AtomicU32 = AtomicU32::new(0);
/// What the menu shows changed since it last looked ([`Redraw`]).
static REDRAW: Redraw = Redraw::new();
/// Every weather type in the title's table: (title type index, hash).
/// The menu offers those [`offered`] says.
static TYPES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
static TYPES_READY: AtomicU8 = AtomicU8::new(0);

/// Which control a result is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Weather = 1,
    Hour = 2,
    Freeze = 3,
}

/// What came of a request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Applied = 1,
    /// Something owns it now ([`Busy`] says what, via [`not_now_why`]).
    NotNow = 2,
    /// The title refused it or read back wrong (the log says).
    Failed = 3,
}

/// Why a request is refused ("not now"): the one condition of [`Gate`]
/// that refused it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Busy {
    /// The game's mission flag (its SET_MISSION_FLAG native, title+0x3E9_5DE0,
    /// is the only writer): a mission owns the weather and the clock.
    Mission = 1,
    /// The game's own "clock paused" test (title+0x301_3890) is true: a
    /// script (PAUSE_CLOCK, cleared when that script ends) or a scene paused
    /// the clock, so it owns it.
    ClockPaused = 2,
    /// Scripted atmosphere presets are active (weather only).
    Preset = 3,
    /// A weather change-over is running, e.g. the 45 s one the game starts
    /// when a held type goes back to the schedule (weather only).
    Overtime = 4,
    /// A script is blending the weather between two types (weather only).
    ScriptBlend = 5,
}

impl Busy {
    fn from_u32(v: u32) -> Option<Self> {
        Some(match v {
            1 => Self::Mission,
            2 => Self::ClockPaused,
            3 => Self::Preset,
            4 => Self::Overtime,
            5 => Self::ScriptBlend,
            _ => return None,
        })
    }

    /// The menu's text for it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Mission => "look.world.status.not_now.mission",
            Self::ClockPaused => "look.world.status.not_now.clock_paused",
            Self::Preset => "look.world.status.not_now.preset",
            Self::Overtime => "look.world.status.not_now.overtime",
            Self::ScriptBlend => "look.world.status.not_now.script_blend",
        }
    }

    /// The log's name for it.
    pub fn en(self) -> &'static str {
        match self {
            Self::Mission => "a mission runs (mission flag set)",
            Self::ClockPaused => "a script or scene paused the clock",
            Self::Preset => "scripted atmosphere presets active",
            Self::Overtime => "a weather change-over runs",
            Self::ScriptBlend => "a script blends the weather",
        }
    }
}

/// What the gates of the world controls read from the title, each frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Gate {
    /// The game's mission flag.
    pub mission: u8,
    /// The two bytes the game's "clock paused" test ORs: the script
    /// PAUSE_CLOCK byte and the scene's.
    pub clock_paused_script: u8,
    pub clock_paused_scene: u8,
    /// Active atmosphere presets.
    pub presets: u32,
    /// The change-over's target type, `-1` none.
    pub overtime: i32,
    /// A script's weather blend, from/to (`-1` none).
    pub blend_from: i32,
    pub blend_to: i32,
}

impl Gate {
    /// Free roam with nothing running.
    pub const FREE: Self = Self {
        mission: 0,
        clock_paused_script: 0,
        clock_paused_scene: 0,
        presets: 0,
        overtime: -1,
        blend_from: -1,
        blend_to: -1,
    };

    /// Why the weather may not be set now (`None`: it may). A mission, its
    /// presets, a change-over or a script's blend each drive the weather.
    pub fn weather(&self) -> Option<Busy> {
        if self.mission != 0 {
            Some(Busy::Mission)
        } else if self.presets != 0 {
            Some(Busy::Preset)
        } else if self.overtime != -1 {
            Some(Busy::Overtime)
        } else if self.blend_from != -1 && self.blend_to != -1 {
            Some(Busy::ScriptBlend)
        } else {
            None
        }
    }

    /// Why the clock may not be set or frozen now (`None`: it may). Only
    /// what owns the clock refuses it: a mission, or a script or scene that
    /// paused it, as the game's own test says (`(byte | byte) & 1`). The
    /// weather's state never does: the game's clock update and clock
    /// natives read none of it.
    pub fn clock(&self) -> Option<Busy> {
        if self.mission != 0 {
            Some(Busy::Mission)
        } else if (self.clock_paused_script | self.clock_paused_scene) & 1 != 0 {
            Some(Busy::ClockPaused)
        } else {
            None
        }
    }

    /// Every value read, for the refusal's log line.
    pub fn values(&self) -> String {
        format!(
            "mission flag {}, clock paused script/scene {}/{}, presets {}, change-over #{}, script blend #{}/#{}",
            self.mission,
            self.clock_paused_script,
            self.clock_paused_scene,
            self.presets,
            self.overtime,
            self.blend_from,
            self.blend_to
        )
    }

    /// The refusal's log line for `what` ("clock change"), refused by `why`.
    pub fn refusal(&self, what: &str, why: Busy) -> String {
        format!("world: {what} not now: {} ({})", why.en(), self.values())
    }
}

fn epoch() -> Instant {
    static E: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *E.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    Instant::now().saturating_duration_since(epoch()).as_millis() as u64 + 1
}

// --- The menu's side -------------------------------------------------------

/// The weather to set: a type index, or [`SCHEDULE`].
pub fn ask_weather(to: i32) {
    WEATHER_REQ.store(to, Ordering::Release);
    LAST.store(0, Ordering::Release);
}

/// The hour (0..=23) to move the clock forward to.
pub fn ask_hour(hour: u32) {
    if hour < 24 {
        HOUR_REQ.store(hour as i32, Ordering::Release);
        LAST.store(0, Ordering::Release);
    }
}

/// Freeze the clock, or let it run.
pub fn ask_freeze(on: bool) {
    FREEZE_REQ.store(i8::from(on), Ordering::Release);
    LAST.store(0, Ordering::Release);
}

/// Whether the controls work in this run.
pub fn available() -> bool {
    AVAILABLE.load(Ordering::Acquire)
}

/// The clock as last read: (hour, minute).
pub fn clock() -> Option<(u32, u32)> {
    let h = NOW_HOUR.load(Ordering::Acquire);
    let m = NOW_MIN.load(Ordering::Acquire);
    (h >= 0 && m >= 0).then_some((h as u32, m as u32))
}

/// The type shown now.
pub fn now_type() -> Option<u32> {
    u32::try_from(NOW_TYPE.load(Ordering::Acquire)).ok()
}

/// The type the player holds, if any.
pub fn held() -> Option<u32> {
    u32::try_from(HELD.load(Ordering::Acquire)).ok()
}

/// The menu's type the held one was asked as.
pub fn held_as() -> Option<u32> {
    held().and(u32::try_from(HELD_AS.load(Ordering::Acquire)).ok())
}

/// Whether the clock is stopped (read back from the title each frame).
pub fn frozen() -> bool {
    FROZEN.load(Ordering::Acquire)
}

/// The types the menu offers, in the title's order: (index, hash).
pub fn types() -> Vec<(u32, u32)> {
    TYPES.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().filter(|&(_, h)| offered(h)).collect()
}

/// Every type in the title's table, offered or not: (index, hash).
pub fn all_types() -> Vec<(u32, u32)> {
    TYPES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The hash of the title's type `index`, once the types are read.
pub fn hash_of(index: u32) -> Option<u32> {
    TYPES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|&&(i, _)| i == index).map(|&(_, h)| h)
}

/// Type `index` as the menu shows it: `#36 Rain`, or `Weather #36` for a
/// type not in [`KNOWN_TYPES`].
pub fn label(index: u32) -> String {
    label_with(index, hash_of(index), larp_core::i18n::text, larp_core::i18n::format)
}

/// [`label`] in English, for log lines.
pub fn label_en(index: u32) -> String {
    label_with(index, hash_of(index), larp_core::i18n::english, larp_core::i18n::format_english)
}

/// A type's name: its family, then cool, then its season or mission.
fn label_with(
    index: u32,
    hash: Option<u32>,
    text: fn(&str) -> &str,
    format: fn(&str, &[&dyn std::fmt::Display]) -> String,
) -> String {
    let Some(k) = hash.and_then(known) else {
        return format("look.world.weather.type", &[&format_args!("#{index}")]);
    };
    let name = if k.season == Season::Mission {
        format("look.world.weather.mission", &[&k.family])
    } else {
        let mut name = text(&format!("look.world.weather.name.{}", k.family)).to_owned();
        if k.cool {
            name = format("look.world.weather.cool", &[&name]);
        }
        match k.season.key() {
            Some(key) => format(key, &[&name]),
            None => name,
        }
    };
    format!("#{index} {name}")
}

/// What the menu says under a control: the request waits (`Some(None)`),
/// or how the last one went; `None` when there is nothing to say.
pub fn status(kind: Kind) -> Option<Option<Outcome>> {
    let pending = match kind {
        Kind::Weather => WEATHER_REQ.load(Ordering::Acquire) != NONE,
        Kind::Hour => HOUR_REQ.load(Ordering::Acquire) != NONE,
        Kind::Freeze => FREEZE_REQ.load(Ordering::Acquire) >= 0,
    };
    if pending {
        return Some(None);
    }
    let last = LAST.load(Ordering::Acquire);
    if (last >> 8) & 0xFF != kind as u32 {
        return None;
    }
    Some(match last & 0xFF {
        1 => Some(Outcome::Applied),
        2 => Some(Outcome::NotNow),
        _ => Some(Outcome::Failed),
    })
}

/// Why the last request of `kind` was refused, if it was and the hook said.
pub fn not_now_why(kind: Kind) -> Option<Busy> {
    let last = LAST.load(Ordering::Acquire);
    ((last >> 8) & 0xFF == kind as u32 && last & 0xFF == Outcome::NotNow as u32)
        .then(|| Busy::from_u32(last >> 16))
        .flatten()
}

/// Whether the game's update ran in the last second (not paused, in play).
pub fn in_play() -> bool {
    let last = LAST_TICK.load(Ordering::Acquire);
    last != 0 && now_ms().saturating_sub(last) < 1000
}

/// Whether the menu is to show the world rows anew now: something it
/// shows changed since the last call, a read-back value at most once a
/// [`READBACK_EVERY_MS`] ([`Redraw`]).
pub fn take_dirty() -> bool {
    REDRAW.take(now_ms())
}

/// A read-back change (the hour, the schedule's type) is shown at most
/// this often. Each showing draws the whole menu anew (the new look paints
/// the whole output).
pub const READBACK_EVERY_MS: u64 = 1000;

/// When the menu shows the world rows anew. A result, a refusal, the held
/// type, the frozen state and the type list are shown at once; a value
/// read back from the game (the hour, the schedule's type now) at most
/// once a [`READBACK_EVERY_MS`], and with the next showing for any other
/// reason. The minute is not shown, so it asks for nothing.
struct Redraw {
    /// Changed, shown at once.
    at_once: AtomicBool,
    /// A read-back value changed.
    readback: AtomicBool,
    /// When a read-back change was last shown on its own (`0`: never).
    readback_shown: AtomicU64,
}

impl Redraw {
    const fn new() -> Self {
        Self { at_once: AtomicBool::new(false), readback: AtomicBool::new(false), readback_shown: AtomicU64::new(0) }
    }

    fn at_once(&self) {
        self.at_once.store(true, Ordering::Release);
    }

    fn readback(&self) {
        self.readback.store(true, Ordering::Release);
    }

    /// Whether to show anew at `now` (ms), taking what asked for it.
    fn take(&self, now: u64) -> bool {
        if self.at_once.swap(false, Ordering::AcqRel) {
            // The read-back as it stands goes with it.
            self.readback.store(false, Ordering::Release);
            return true;
        }
        let last = self.readback_shown.load(Ordering::Acquire);
        if (last == 0 || now.saturating_sub(last) >= READBACK_EVERY_MS) && self.readback.swap(false, Ordering::AcqRel) {
            self.readback_shown.store(now, Ordering::Release);
            return true;
        }
        false
    }
}

// --- The hook's side -------------------------------------------------------

/// The hooks are in place (or not).
pub fn set_available(on: bool) {
    AVAILABLE.store(on, Ordering::Release);
}

/// The weather request, taken.
pub fn take_weather() -> Option<i32> {
    Some(WEATHER_REQ.swap(NONE, Ordering::AcqRel)).filter(|&r| r != NONE)
}

/// The hour request, taken.
pub fn take_hour() -> Option<u32> {
    u32::try_from(HOUR_REQ.swap(NONE, Ordering::AcqRel)).ok()
}

/// The freeze request, taken.
pub fn take_freeze() -> Option<bool> {
    match FREEZE_REQ.swap(-1, Ordering::AcqRel) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Every request dropped (a save was loaded).
pub fn drop_requests() {
    WEATHER_REQ.store(NONE, Ordering::Release);
    HOUR_REQ.store(NONE, Ordering::Release);
    FREEZE_REQ.store(-1, Ordering::Release);
}

/// The type the player holds (`None`: back to the schedule).
pub fn set_held(to: Option<u32>) {
    hold(to, to);
}

/// The player holds type `to`, asked in the menu as `asked`.
pub fn hold(to: Option<u32>, asked: Option<u32>) {
    let v = to.and_then(|t| i32::try_from(t).ok()).unwrap_or(-1);
    let a = asked.filter(|_| v >= 0).and_then(|t| i32::try_from(t).ok()).unwrap_or(-1);
    HELD_AS.store(a, Ordering::Release);
    if HELD.swap(v, Ordering::AcqRel) != v {
        REDRAW.at_once();
    }
}

/// How a request went.
pub fn done(kind: Kind, outcome: Outcome) {
    LAST.store(((kind as u32) << 8) | outcome as u32, Ordering::Release);
    REDRAW.at_once();
}

/// A request refused now, by `why`.
pub fn not_now(kind: Kind, why: Busy) {
    LAST.store(((why as u32) << 16) | ((kind as u32) << 8) | Outcome::NotNow as u32, Ordering::Release);
    REDRAW.at_once();
}

/// What the hook read this frame.
pub fn publish(free_roam: bool, hour: i32, minute: i32, now_type: i32, frozen: bool) {
    FREE_ROAM.store(free_roam, Ordering::Release);
    // The menu shows the hour, not the minute (`settings::menu::hour_value`).
    NOW_MIN.store(minute, Ordering::Release);
    let hour_changed = NOW_HOUR.swap(hour, Ordering::AcqRel) != hour;
    let type_changed = NOW_TYPE.swap(now_type, Ordering::AcqRel) != now_type;
    if FROZEN.swap(frozen, Ordering::AcqRel) != frozen {
        REDRAW.at_once();
    }
    if hour_changed || type_changed {
        REDRAW.readback();
    }
    LAST_TICK.store(now_ms(), Ordering::Release);
}

/// Whether the last frame read was in free roam.
pub fn free_roam() -> bool {
    FREE_ROAM.load(Ordering::Acquire)
}

/// Every type in the title's table, in its order, once (true if this call
/// set them).
pub fn set_types(list: Vec<(u32, u32)>) -> bool {
    if TYPES_READY.swap(1, Ordering::AcqRel) != 0 {
        return false;
    }
    *TYPES.lock().unwrap_or_else(|e| e.into_inner()) = list;
    REDRAW.at_once();
    true
}

/// Whether the types were set.
pub fn types_ready() -> bool {
    TYPES_READY.load(Ordering::Acquire) != 0
}

/// The menu's `k`-th offered type asked (as [`types`] lists them).
pub fn ask_offered(k: usize) {
    if let Some(&(i, _)) = types().get(k)
        && let Ok(i) = i32::try_from(i)
    {
        ask_weather(i);
    }
}

/// Where the title's type `index` stands among the offered ([`types`]).
pub fn offered_position(index: u32) -> Option<usize> {
    types().iter().position(|&(i, _)| i == index)
}

// --- The title's weather types ---------------------------------------------

/// Where a weather type belongs in the year (its name's suffix in the
/// title's `weather.xml`), or that it is a mission's or an old one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Season {
    /// `AM_…` with no season suffix: the year-round types.
    AllYear,
    /// `…_W`.
    Winter,
    /// `…_Sp`.
    Spring,
    /// `…_Su`.
    Summer,
    /// `…_Au`.
    Autumn,
    /// `AM_MISSION_…`: a mission's look; a plain type like the others.
    Mission,
    /// The old names without `AM_` (`RAIN`, `SandStorm`, …).
    Old,
}

impl Season {
    /// The locale key that adds the season to a name.
    fn key(self) -> Option<&'static str> {
        match self {
            Season::Winter => Some("look.world.weather.season.winter"),
            Season::Spring => Some("look.world.weather.season.spring"),
            Season::Summer => Some("look.world.weather.season.summer"),
            Season::Autumn => Some("look.world.weather.season.autumn"),
            Season::Old => Some("look.world.weather.season.old"),
            Season::AllYear | Season::Mission => None,
        }
    }
}

/// Whether the menu offers a type, and why not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Use {
    Offered,
    /// An old name the game itself sends elsewhere: its weather lookup by
    /// name (title `0x1CD_5210`) first maps it through `weather.xml`'s
    /// `WeatherTypeIndirectionList` to the type with this hash. The game
    /// never shows it under its own index, and the menu offers the target.
    AliasOf(u32),
    /// `HAIL`: the same list sends it to `AM_Hail`, which the title does
    /// not have, so the lookup finds nothing and the game never shows it.
    Retired,
    /// `CALIBRATION`: a calibration type for the art team (`w_calibration`).
    Calibration,
}

/// One of the title's weather types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KnownType {
    /// joaat of [`Self::name`], as the title's table holds it.
    pub hash: u32,
    /// Its `<Name>` in `weather.xml`; empty for a mission look (left out).
    pub name: &'static str,
    /// Its locale key (`look.world.weather.name.<family>`); a mission look's number.
    pub family: &'static str,
    /// A cooler variant (`_cool`, `_coolN`).
    pub cool: bool,
    pub season: Season,
    pub kept: Use,
}

const fn t(hash: u32, name: &'static str, family: &'static str, cool: bool, season: Season, kept: Use) -> KnownType {
    KnownType { hash, name, family, cool, season, kept }
}

/// The title's 168 weather types, in its table's order, from its own
/// `common:/data/levels/…/weather.xml` (`<WeatherTypes>`, game 1.0.2.1,
/// read from our local copy of `common.rpf`). Every hash matches the
/// table the title logged (`world: weather types 168 …`, a test run).
///
/// The 13 mission looks (`AM_MISSION_…`, #155–167) are listed by hash only:
/// their names are mission names (spoilers), so this public tree leaves the
/// name out and the menu shows them as "Mission look 1" … "Mission look 13".
pub const KNOWN_TYPES: &[KnownType] = &[
    t(0xF5A87B65, "HIGHPRESSURE", "highpressure", false, Season::Old, Use::AliasOf(0x631A746F)),
    t(0x614A1F91, "SUNNY", "sunny", false, Season::Old, Use::AliasOf(0x57F53C65)),
    t(0x5974E8E5, "MISTY", "misty", false, Season::Old, Use::AliasOf(0x600EB461)),
    t(0xD61BDE01, "FOG", "fog", false, Season::Old, Use::AliasOf(0x9033FF87)),
    t(0x30FDAF5C, "CLOUDS", "clouds", false, Season::Old, Use::AliasOf(0x744768B7)),
    t(0xBB898D2D, "OVERCAST", "overcast", false, Season::Old, Use::AliasOf(0x5EBC0DF0)),
    t(0x19D4F1D9, "OVERCASTDARK", "overcast_dark", false, Season::Old, Use::AliasOf(0xA3B49346)),
    t(0x995C7F44, "DRIZZLE", "drizzle", false, Season::Old, Use::AliasOf(0x1A537E25)),
    t(0x54A69840, "RAIN", "rain", false, Season::Old, Use::AliasOf(0x2F55E2BE)),
    t(0xB677829F, "THUNDER", "thunder", false, Season::Old, Use::AliasOf(0xFA4D667F)),
    t(0x7C1C4A13, "THUNDERSTORM", "thunderstorm", false, Season::Old, Use::AliasOf(0xFA4D667F)),
    t(0x320D0951, "HURRICANE", "hurricane", false, Season::Old, Use::AliasOf(0x03653F47)),
    t(0xE72679D5, "SHOWER", "shower", false, Season::Old, Use::AliasOf(0x45FE30AC)),
    t(0x75A9E268, "HAIL", "hail", false, Season::Old, Use::Retired),
    t(0xB17F6111, "SandStorm", "sandstorm", false, Season::Old, Use::Offered),
    t(0xA5285968, "CALIBRATION", "calibration", false, Season::Old, Use::Calibration),
    t(0xCD489A71, "AM_OVERCAST_LIGHT", "overcast_light", false, Season::AllYear, Use::Offered),
    t(0x631A746F, "AM_HighPressure", "highpressure", false, Season::AllYear, Use::Offered),
    t(0x6014DE95, "AM_HighPressure_cool", "highpressure", true, Season::AllYear, Use::Offered),
    t(0xCF3A0F21, "AM_Clear", "clear", false, Season::AllYear, Use::Offered),
    t(0x8063D721, "AM_Clear_cool", "clear", true, Season::AllYear, Use::Offered),
    t(0x57F53C65, "AM_Sunny", "sunny", false, Season::AllYear, Use::Offered),
    t(0x600EB461, "AM_Misty", "misty", false, Season::AllYear, Use::Offered),
    t(0x9B48E592, "AM_PatchyMist", "patchy_mist", false, Season::AllYear, Use::Offered),
    t(0x9033FF87, "AM_Fog", "fog", false, Season::AllYear, Use::Offered),
    t(0x6563BA05, "AM_VeryFoggy", "very_foggy", false, Season::AllYear, Use::Offered),
    t(0x4C624F34, "AM_Scattered_Clouds", "scattered_clouds", false, Season::AllYear, Use::Offered),
    t(0x744768B7, "AM_Clouds", "clouds", false, Season::AllYear, Use::Offered),
    t(0xE606165B, "AM_Mixed", "mixed", false, Season::AllYear, Use::Offered),
    t(0xA3B49346, "AM_Mixed_Heavy", "mixed_heavy", false, Season::AllYear, Use::Offered),
    t(0xBCA2F75C, "AM_Overcast_Bright", "overcast_bright", false, Season::AllYear, Use::Offered),
    t(0x5EBC0DF0, "AM_Overcast", "overcast", false, Season::AllYear, Use::Offered),
    t(0x1FE6D881, "AM_Haze", "haze", false, Season::AllYear, Use::Offered),
    t(0x379A9462, "AM_Haze_Cool", "haze", true, Season::AllYear, Use::Offered),
    t(0x5299CDA2, "AM_VeryHaze", "very_haze", false, Season::AllYear, Use::Offered),
    t(0xC989B7CA, "AM_HeavyRain", "heavy_rain", false, Season::AllYear, Use::Offered),
    t(0x2F55E2BE, "AM_Rain", "rain", false, Season::AllYear, Use::Offered),
    t(0x45FE30AC, "AM_Shower", "shower", false, Season::AllYear, Use::Offered),
    t(0x4C70F697, "AM_HeavyShowerA", "heavy_shower_a", false, Season::AllYear, Use::Offered),
    t(0x5F161BE1, "AM_HeavyShowerB", "heavy_shower_b", false, Season::AllYear, Use::Offered),
    t(0x1A537E25, "AM_Drizzle", "drizzle", false, Season::AllYear, Use::Offered),
    t(0x65579A43, "AM_Thunder", "thunder", false, Season::AllYear, Use::Offered),
    t(0xD3219601, "AM_Thunder_Lightning", "thunder_lightning", false, Season::AllYear, Use::Offered),
    t(0xFA4D667F, "AM_Thunder_Storm", "thunderstorm", false, Season::AllYear, Use::Offered),
    t(0x06695AA4, "AM_Tropical_Storm", "tropical_storm", false, Season::AllYear, Use::Offered),
    t(0x03653F47, "AM_Hurricane", "hurricane", false, Season::AllYear, Use::Offered),
    t(0xF54C62EE, "AM_Convection", "convection", false, Season::AllYear, Use::Offered),
    t(0xAEB5CE91, "AM_Seafog", "seafog", false, Season::AllYear, Use::Offered),
    t(0x93874CE2, "AM_HighPressure_W", "highpressure", false, Season::Winter, Use::Offered),
    t(0x2ADBAD80, "AM_HighPressure_coolN_W", "highpressure", true, Season::Winter, Use::Offered),
    t(0xE7392360, "AM_Clear_W", "clear", false, Season::Winter, Use::Offered),
    t(0x4965BB04, "AM_Clear_coolN_W", "clear", true, Season::Winter, Use::Offered),
    t(0x065B91AE, "AM_Sunny_W", "sunny", false, Season::Winter, Use::Offered),
    t(0x6C34436A, "AM_Mixed_W", "mixed", false, Season::Winter, Use::Offered),
    t(0x839EF13C, "AM_Misty_W", "misty", false, Season::Winter, Use::Offered),
    t(0x649B7554, "AM_PatchyMist_W", "patchy_mist", false, Season::Winter, Use::Offered),
    t(0xC8702166, "AM_Fog_W", "fog", false, Season::Winter, Use::Offered),
    t(0xE20F6B29, "AM_VeryFoggy_W", "very_foggy", false, Season::Winter, Use::Offered),
    t(0xFFC32DA9, "AM_Overcast_Bright_W", "overcast_bright", false, Season::Winter, Use::Offered),
    t(0x84AFB8DC, "AM_Scattered_Clouds_W", "scattered_clouds", false, Season::Winter, Use::Offered),
    t(0x42E1B4E4, "AM_Drizzle_W", "drizzle", false, Season::Winter, Use::Offered),
    t(0x29FEDF36, "AM_Shower_W", "shower", false, Season::Winter, Use::Offered),
    t(0xD8EB1714, "AM_Convection_W", "convection", false, Season::Winter, Use::Offered),
    t(0x8B0F7305, "AM_Seafog_W", "seafog", false, Season::Winter, Use::Offered),
    t(0x4C4EFB9C, "AM_HighPressure_Sp", "highpressure", false, Season::Spring, Use::Offered),
    t(0x99B2C992, "AM_HighPressure_CoolN_Sp", "highpressure", true, Season::Spring, Use::Offered),
    t(0x03B6A39B, "AM_Clear_Sp", "clear", false, Season::Spring, Use::Offered),
    t(0x5C46EF51, "AM_Sunny_Sp", "sunny", false, Season::Spring, Use::Offered),
    t(0xA710CC6B, "AM_Scattered_Clouds_Sp", "scattered_clouds", false, Season::Spring, Use::Offered),
    t(0xD544E88C, "AM_Mixed_Sp", "mixed", false, Season::Spring, Use::Offered),
    t(0x338D5A98, "AM_Overcast_Bright_Sp", "overcast_bright", false, Season::Spring, Use::Offered),
    t(0xA12D089E, "AM_Clouds_Sp", "clouds", false, Season::Spring, Use::Offered),
    t(0x7FD1ED76, "AM_Drizzle_Sp", "drizzle", false, Season::Spring, Use::Offered),
    t(0x53C9E2F1, "AM_Rain_Sp", "rain", false, Season::Spring, Use::Offered),
    t(0x2CEDDAA8, "AM_HeavyRain_Sp", "heavy_rain", false, Season::Spring, Use::Offered),
    t(0xFB24BC2D, "AM_Shower_Sp", "shower", false, Season::Spring, Use::Offered),
    t(0x8A190DDB, "AM_Shower_Clear_Sp", "shower_clear", false, Season::Spring, Use::Offered),
    t(0x36B0AE4D, "AM_Shower_Mixed_Sp", "shower_mixed", false, Season::Spring, Use::Offered),
    t(0xFFD5D8B7, "AM_Shower_MixedH_Sp", "shower_mixed_heavy", false, Season::Spring, Use::Offered),
    t(0x15E652CD, "AM_Shower_Thin_Sp", "shower_thin", false, Season::Spring, Use::Offered),
    t(0x33001E02, "AM_Shower_Thick_Sp", "shower_thick", false, Season::Spring, Use::Offered),
    t(0xC1806B5A, "AM_Convection_Sp", "convection", false, Season::Spring, Use::Offered),
    t(0xA8ABA221, "AM_Misty_Sp", "misty", false, Season::Spring, Use::Offered),
    t(0x536616C0, "AM_PatchyMist_Sp", "patchy_mist", false, Season::Spring, Use::Offered),
    t(0x03F7CF58, "AM_Fog_Sp", "fog", false, Season::Spring, Use::Offered),
    t(0x675355EA, "AM_VeryFoggy_Sp", "very_foggy", false, Season::Spring, Use::Offered),
    t(0x5F2A5843, "AM_Seafog_Sp", "seafog", false, Season::Spring, Use::Offered),
    t(0xF1444588, "AM_HighPressure_Su", "highpressure", false, Season::Summer, Use::Offered),
    t(0xB6D609DB, "AM_Clear_Su", "clear", false, Season::Summer, Use::Offered),
    t(0x939FDE02, "AM_Sunny_Su", "sunny", false, Season::Summer, Use::Offered),
    t(0x194E77F6, "AM_Clear_Cool_Su", "clear", true, Season::Summer, Use::Offered),
    t(0xF0D2DFEE, "AM_Scattered_Clouds_Su", "scattered_clouds", false, Season::Summer, Use::Offered),
    t(0xA16949BE, "AM_Scattered_Cool_Clouds_Su", "scattered_clouds", true, Season::Summer, Use::Offered),
    t(0x8C065E51, "AM_Clouds_Su", "clouds", false, Season::Summer, Use::Offered),
    t(0xF9355365, "AM_Haze_Su", "haze", false, Season::Summer, Use::Offered),
    t(0x825BB78A, "AM_Haze_Cool_Su", "haze", true, Season::Summer, Use::Offered),
    t(0xCFC8C858, "AM_VeryHaze_Su", "very_haze", false, Season::Summer, Use::Offered),
    t(0x3A56B2B2, "AM_Mixed_Su", "mixed", false, Season::Summer, Use::Offered),
    t(0xEB29AE48, "AM_Mixed_Cool_Su", "mixed", true, Season::Summer, Use::Offered),
    t(0x7CA23E01, "AM_Mixed_Heavy_Su", "mixed_heavy", false, Season::Summer, Use::Offered),
    t(0xCC230BC1, "AM_Overcast_Bright_Su", "overcast_bright", false, Season::Summer, Use::Offered),
    t(0x1A562D08, "AM_Overcast_Bright_Cool_Su", "overcast_bright", true, Season::Summer, Use::Offered),
    t(0x0F245231, "AM_Overcast_Su", "overcast", false, Season::Summer, Use::Offered),
    t(0xB277204A, "AM_Rain_Su", "rain", false, Season::Summer, Use::Offered),
    t(0xF5D36C70, "AM_HeavyRain_Su", "heavy_rain", false, Season::Summer, Use::Offered),
    t(0x28591695, "AM_Shower_Su", "shower", false, Season::Summer, Use::Offered),
    t(0x4049FA3A, "AM_Shower_Clear_Su", "shower_clear", false, Season::Summer, Use::Offered),
    t(0xABF218CE, "AM_Shower_Mixed_Su", "shower_mixed", false, Season::Summer, Use::Offered),
    t(0xC804E97E, "AM_Shower_MixedH_Su", "shower_mixed_heavy", false, Season::Summer, Use::Offered),
    t(0x414EA9A1, "AM_Shower_Thin_Su", "shower_thin", false, Season::Summer, Use::Offered),
    t(0xC9FDCC1F, "AM_Shower_Thick_Su", "shower_thick", false, Season::Summer, Use::Offered),
    t(0x69826357, "AM_HeavyShowerA_Su", "heavy_shower_a", false, Season::Summer, Use::Offered),
    t(0x638B5A04, "AM_HeavyShowerB_Su", "heavy_shower_b", false, Season::Summer, Use::Offered),
    t(0x67523C6F, "AM_Drizzle_Su", "drizzle", false, Season::Summer, Use::Offered),
    t(0xCF40F840, "AM_Thunder_Su", "thunder", false, Season::Summer, Use::Offered),
    t(0x84FD42DC, "AM_Thunder_Thick_Su", "thunder_thick", false, Season::Summer, Use::Offered),
    t(0x5B0FC684, "AM_Thunder_Lightning_Su", "thunder_lightning", false, Season::Summer, Use::Offered),
    t(0x770D508E, "AM_Thunder_Storm_Su", "thunderstorm", false, Season::Summer, Use::Offered),
    t(0x48277893, "AM_Tropical_Storm_Su", "tropical_storm", false, Season::Summer, Use::Offered),
    t(0x1CC021E0, "AM_Convection_Su", "convection", false, Season::Summer, Use::Offered),
    t(0x66A5C215, "AM_HighPressure_Au", "highpressure", false, Season::Autumn, Use::Offered),
    t(0xA0730CC0, "AM_Clear_Au", "clear", false, Season::Autumn, Use::Offered),
    t(0x1FEF95B5, "AM_Clear_Cool_Au", "clear", true, Season::Autumn, Use::Offered),
    t(0x73E28C8A, "AM_Sunny_Au", "sunny", false, Season::Autumn, Use::Offered),
    t(0x43F7D610, "AM_Scattered_Clouds_Au", "scattered_clouds", false, Season::Autumn, Use::Offered),
    t(0x5F207315, "AM_Scattered_Clouds_Cool_Au", "scattered_clouds", true, Season::Autumn, Use::Offered),
    t(0xA981634B, "AM_Clouds_Au", "clouds", false, Season::Autumn, Use::Offered),
    t(0x5D5771EB, "AM_Mixed_Au", "mixed", false, Season::Autumn, Use::Offered),
    t(0xB6FBE7B4, "AM_Mixed_Heavy_Au", "mixed_heavy", false, Season::Autumn, Use::Offered),
    t(0x39B6473A, "AM_Haze_Au", "haze", false, Season::Autumn, Use::Offered),
    t(0xEB89E1AB, "AM_Overcast_Bright_Au", "overcast_bright", false, Season::Autumn, Use::Offered),
    t(0x4329EF95, "AM_Overcast_Au", "overcast", false, Season::Autumn, Use::Offered),
    t(0x2FA24E77, "AM_Rain_Au", "rain", false, Season::Autumn, Use::Offered),
    t(0x504870D9, "AM_HeavyRain_Au", "heavy_rain", false, Season::Autumn, Use::Offered),
    t(0x09A18F8E, "AM_Shower_Au", "shower", false, Season::Autumn, Use::Offered),
    t(0x8A3BC54C, "AM_Shower_Clear_Au", "shower_clear", false, Season::Autumn, Use::Offered),
    t(0xD7247F6A, "AM_Shower_Mixed_Au", "shower_mixed", false, Season::Autumn, Use::Offered),
    t(0x01596B6E, "AM_Shower_MixedH_Au", "shower_mixed_heavy", false, Season::Autumn, Use::Offered),
    t(0x4686F736, "AM_Shower_Thin_Au", "shower_thin", false, Season::Autumn, Use::Offered),
    t(0x92B2C984, "AM_Shower_Thick_Au", "shower_thick", false, Season::Autumn, Use::Offered),
    t(0x58882776, "AM_HeavyShowerA_Au", "heavy_shower_a", false, Season::Autumn, Use::Offered),
    t(0x3FD1FE72, "AM_HeavyShowerB_Au", "heavy_shower_b", false, Season::Autumn, Use::Offered),
    t(0x748A55E2, "AM_Drizzle_Au", "drizzle", false, Season::Autumn, Use::Offered),
    t(0xCE56F454, "AM_Thunder_Au", "thunder", false, Season::Autumn, Use::Offered),
    t(0x12704DF4, "AM_Thunder_Thick_Au", "thunder_thick", false, Season::Autumn, Use::Offered),
    t(0x437DDD7D, "AM_Thunder_Lightning_Au", "thunder_lightning", false, Season::Autumn, Use::Offered),
    t(0xCAE7FD46, "AM_Thunder_Storm_Au", "thunderstorm", false, Season::Autumn, Use::Offered),
    t(0x0B40AF36, "AM_Tropical_Storm_Au", "tropical_storm", false, Season::Autumn, Use::Offered),
    t(0x2392C7AC, "AM_Hurricane_Au", "hurricane", false, Season::Autumn, Use::Offered),
    t(0x75565573, "AM_Misty_Au", "misty", false, Season::Autumn, Use::Offered),
    t(0x098EF45B, "AM_PatchyMist_Au", "patchy_mist", false, Season::Autumn, Use::Offered),
    t(0xE6BD6234, "AM_Fog_Au", "fog", false, Season::Autumn, Use::Offered),
    t(0xB2AF5041, "AM_VeryFoggy_Au", "very_foggy", false, Season::Autumn, Use::Offered),
    t(0xAAF11679, "AM_Convection_Au", "convection", false, Season::Autumn, Use::Offered),
    t(0x9837EAC2, "AM_Seafog_Au", "seafog", false, Season::Autumn, Use::Offered),
    t(0x628E100A, "", "1", false, Season::Mission, Use::Offered),
    t(0x510B3E60, "", "2", false, Season::Mission, Use::Offered),
    t(0x666C0C6D, "", "3", false, Season::Mission, Use::Offered),
    t(0x8547D6E5, "", "4", false, Season::Mission, Use::Offered),
    t(0x8F5BD925, "", "5", false, Season::Mission, Use::Offered),
    t(0xC08AA363, "", "6", false, Season::Mission, Use::Offered),
    t(0x5FC97822, "", "7", false, Season::Mission, Use::Offered),
    t(0x8AE060C5, "", "8", false, Season::Mission, Use::Offered),
    t(0x7CB2C46A, "", "9", false, Season::Mission, Use::Offered),
    t(0x552C0D4B, "", "10", false, Season::Mission, Use::Offered),
    t(0xBDE8630A, "", "11", false, Season::Mission, Use::Offered),
    t(0xB5DE659A, "", "12", false, Season::Mission, Use::Offered),
    t(0x3A274B89, "", "13", false, Season::Mission, Use::Offered),
];

/// What the title knows of the type with this hash.
pub fn known(hash: u32) -> Option<&'static KnownType> {
    KNOWN_TYPES.iter().find(|k| k.hash == hash)
}

/// Whether the menu offers the type with this hash: every type except an
/// old alias, `HAIL` and `CALIBRATION` ([`Use`]). A type not in
/// [`KNOWN_TYPES`] is offered, under its number.
pub fn offered(hash: u32) -> bool {
    known(hash).is_none_or(|k| k.kept == Use::Offered)
}

/// The title's name hash (Jenkins one-at-a-time, lower case).
pub fn joaat(name: &str) -> u32 {
    let mut h = 0u32;
    for b in name.bytes() {
        h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the mailbox is process-wide.
    #[test]
    fn requests_round_trip_through_the_mailbox() {
        // Nothing asked: the hook takes nothing, nothing is held.
        assert_eq!(take_weather(), None);
        assert_eq!(take_hour(), None);
        assert_eq!(take_freeze(), None);
        assert_eq!(held(), None);
        assert_eq!(status(Kind::Weather), None);

        // Asked: waiting until the hook takes it, once.
        ask_weather(5);
        assert_eq!(status(Kind::Weather), Some(None));
        assert_eq!(take_weather(), Some(5));
        assert_eq!(take_weather(), None);
        set_held(Some(5));
        done(Kind::Weather, Outcome::Applied);
        assert_eq!(held(), Some(5));
        assert_eq!(status(Kind::Weather), Some(Some(Outcome::Applied)));
        assert_eq!(status(Kind::Hour), None, "a result is only its own control's");
        assert!(take_dirty());
        assert!(!take_dirty());

        assert_eq!(held_as(), Some(5));
        hold(Some(40), Some(4));
        assert_eq!((held(), held_as()), (Some(40), Some(4)), "held as the variant, shown as asked");

        ask_weather(SCHEDULE);
        assert_eq!(take_weather(), Some(SCHEDULE));
        set_held(None);
        assert_eq!((held(), held_as()), (None, None));

        // Hours out of range are not asked.
        ask_hour(24);
        assert_eq!(take_hour(), None);
        ask_hour(6);
        assert_eq!(take_hour(), Some(6));
        done(Kind::Hour, Outcome::NotNow);
        assert_eq!(status(Kind::Hour), Some(Some(Outcome::NotNow)));
        assert_eq!(not_now_why(Kind::Hour), None, "a refusal without a reason names none");
        // A refusal carries its reason, for its own control only.
        not_now(Kind::Hour, Busy::Mission);
        assert_eq!(status(Kind::Hour), Some(Some(Outcome::NotNow)));
        assert_eq!(not_now_why(Kind::Hour), Some(Busy::Mission));
        assert_eq!((status(Kind::Freeze), not_now_why(Kind::Freeze)), (None, None));
        not_now(Kind::Freeze, Busy::ClockPaused);
        assert_eq!(status(Kind::Freeze), Some(Some(Outcome::NotNow)));
        assert_eq!(not_now_why(Kind::Freeze), Some(Busy::ClockPaused));
        assert_eq!(status(Kind::Hour), None);
        not_now(Kind::Weather, Busy::Overtime);
        assert_eq!(not_now_why(Kind::Weather), Some(Busy::Overtime));
        done(Kind::Weather, Outcome::Applied);
        assert_eq!(not_now_why(Kind::Weather), None, "applied: no reason left over");
        done(Kind::Hour, Outcome::NotNow);

        ask_freeze(true);
        assert_eq!(status(Kind::Freeze), Some(None));
        assert_eq!(take_freeze(), Some(true));
        ask_freeze(false);
        assert_eq!(take_freeze(), Some(false));

        // A loaded save drops what waits.
        ask_weather(3);
        ask_hour(1);
        ask_freeze(true);
        drop_requests();
        assert_eq!((take_weather(), take_hour(), take_freeze()), (None, None, None));

        // The read-back.
        publish(true, 14, 32, 7, true);
        assert_eq!(clock(), Some((14, 32)));
        assert_eq!(now_type(), Some(7));
        assert!(frozen() && free_roam() && in_play());
        assert!(take_dirty());
        publish(true, 14, 32, 7, true);
        assert!(!take_dirty(), "the same read changes nothing shown");
        // The minute is not shown: a new minute in the same hour asks for
        // no showing, now or later.
        let t = now_ms() + 10_000;
        publish(true, 14, 33, 7, true);
        publish(true, 14, 59, 7, true);
        assert_eq!(clock(), Some((14, 59)), "the minute is still read");
        assert!(!REDRAW.take(t) && !REDRAW.take(t + 60_000), "no showing for a minute");
        // A new hour is shown, then the next read-back change not before a second.
        publish(true, 15, 0, 7, true);
        assert!(REDRAW.take(t + 60_000));
        publish(true, 16, 0, 7, true);
        assert!(!REDRAW.take(t + 60_500));
        assert!(REDRAW.take(t + 61_000));
        // The frozen state is shown at once, inside the read-back's second.
        publish(true, 16, 0, 7, false);
        assert!(REDRAW.take(t + 61_001));
        publish(true, 16, 0, 7, true);
        assert!(REDRAW.take(t + 61_002));
        assert!(!REDRAW.take(t + 61_003));
        // The schedule's type now is a read-back value too.
        publish(true, 16, 0, 9, true);
        assert!(!REDRAW.take(t + 61_004));
        assert!(REDRAW.take(t + 62_000));
        // A result and a refusal are shown at once, inside the second, and
        // take the read-back that changed with them along.
        publish(true, 17, 0, 9, true);
        done(Kind::Hour, Outcome::Applied);
        assert!(REDRAW.take(t + 62_001));
        assert!(!REDRAW.take(t + 70_000), "the new hour went with the result");
        not_now(Kind::Hour, Busy::Mission);
        assert!(REDRAW.take(t + 70_001));
        hold(Some(9), Some(9));
        assert!(REDRAW.take(t + 70_002), "a held type at once");
        set_held(None);
        assert!(REDRAW.take(t + 70_003));

        // The type list is set once: the title's table as a test run
        // logged it, plus one type this table does not know.
        let mut table: Vec<(u32, u32)> = (0u32..).zip(LOGGED.iter().copied()).collect();
        table.push((168, 0x1234_5678));
        assert!(set_types(table.clone()));
        assert!(!set_types(vec![]));
        assert_eq!(all_types(), table);

        // Offered: every type but the 13 old aliases, HAIL and CALIBRATION;
        // the unknown one under its number.
        let offered = types();
        let left_out: Vec<u32> = table.iter().map(|&(i, _)| i).filter(|i| offered_position(*i).is_none()).collect();
        assert_eq!(left_out, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15]);
        assert_eq!(offered.len(), 168 - 15 + 1);
        assert_eq!(label_en(36), "#36 Rain");
        assert_eq!(label_en(19), "#19 Clear");
        assert_eq!(label_en(48), "#48 High pressure (winter)");
        assert_eq!(label_en(49), "#49 High pressure, cool (winter)");
        assert_eq!(label_en(160), "#160 Mission look 6");
        assert_eq!(label_en(14), "#14 Sandstorm (old)");
        assert_eq!(label_en(168), "Weather #168");
        assert_eq!(label_en(43), "#43 Thunderstorm");
        assert!(label(36).starts_with("#36 "), "the menu's name is numbered in any language");

        // A pick asks the type the menu shows there, and only that one
        // (a test run's picks #21, #27, #29, #31, #17 and #37 among them).
        let mut names = std::collections::BTreeSet::new();
        for (k, &(i, _)) in offered.iter().enumerate() {
            ask_offered(k);
            assert_eq!(take_weather(), Some(i as i32), "entry {k} asks #{i}");
            set_held(Some(i));
            assert_eq!(offered_position(held_as().unwrap()), Some(k), "and shows as picked");
            assert!(names.insert(label_en(i)), "one name per entry: {}", label_en(i));
        }
        set_held(None);
        for asked in [21, 27, 29, 31, 17, 37] {
            let k = offered_position(asked).unwrap();
            ask_offered(k);
            assert_eq!(take_weather(), Some(asked as i32));
        }
    }

    /// The hashes of the title's weather table, in order, as logged
    /// (`world: weather types 168 (9 offered): #0 0xf5a87b65 …`, a test run).
    const LOGGED: [u32; 168] = [
    0xF5A87B65,
    0x614A1F91,
    0x5974E8E5,
    0xD61BDE01,
    0x30FDAF5C,
    0xBB898D2D,
    0x19D4F1D9,
    0x995C7F44,
    0x54A69840,
    0xB677829F,
    0x7C1C4A13,
    0x320D0951,
    0xE72679D5,
    0x75A9E268,
    0xB17F6111,
    0xA5285968,
    0xCD489A71,
    0x631A746F,
    0x6014DE95,
    0xCF3A0F21,
    0x8063D721,
    0x57F53C65,
    0x600EB461,
    0x9B48E592,
    0x9033FF87,
    0x6563BA05,
    0x4C624F34,
    0x744768B7,
    0xE606165B,
    0xA3B49346,
    0xBCA2F75C,
    0x5EBC0DF0,
    0x1FE6D881,
    0x379A9462,
    0x5299CDA2,
    0xC989B7CA,
    0x2F55E2BE,
    0x45FE30AC,
    0x4C70F697,
    0x5F161BE1,
    0x1A537E25,
    0x65579A43,
    0xD3219601,
    0xFA4D667F,
    0x06695AA4,
    0x03653F47,
    0xF54C62EE,
    0xAEB5CE91,
    0x93874CE2,
    0x2ADBAD80,
    0xE7392360,
    0x4965BB04,
    0x065B91AE,
    0x6C34436A,
    0x839EF13C,
    0x649B7554,
    0xC8702166,
    0xE20F6B29,
    0xFFC32DA9,
    0x84AFB8DC,
    0x42E1B4E4,
    0x29FEDF36,
    0xD8EB1714,
    0x8B0F7305,
    0x4C4EFB9C,
    0x99B2C992,
    0x03B6A39B,
    0x5C46EF51,
    0xA710CC6B,
    0xD544E88C,
    0x338D5A98,
    0xA12D089E,
    0x7FD1ED76,
    0x53C9E2F1,
    0x2CEDDAA8,
    0xFB24BC2D,
    0x8A190DDB,
    0x36B0AE4D,
    0xFFD5D8B7,
    0x15E652CD,
    0x33001E02,
    0xC1806B5A,
    0xA8ABA221,
    0x536616C0,
    0x03F7CF58,
    0x675355EA,
    0x5F2A5843,
    0xF1444588,
    0xB6D609DB,
    0x939FDE02,
    0x194E77F6,
    0xF0D2DFEE,
    0xA16949BE,
    0x8C065E51,
    0xF9355365,
    0x825BB78A,
    0xCFC8C858,
    0x3A56B2B2,
    0xEB29AE48,
    0x7CA23E01,
    0xCC230BC1,
    0x1A562D08,
    0x0F245231,
    0xB277204A,
    0xF5D36C70,
    0x28591695,
    0x4049FA3A,
    0xABF218CE,
    0xC804E97E,
    0x414EA9A1,
    0xC9FDCC1F,
    0x69826357,
    0x638B5A04,
    0x67523C6F,
    0xCF40F840,
    0x84FD42DC,
    0x5B0FC684,
    0x770D508E,
    0x48277893,
    0x1CC021E0,
    0x66A5C215,
    0xA0730CC0,
    0x1FEF95B5,
    0x73E28C8A,
    0x43F7D610,
    0x5F207315,
    0xA981634B,
    0x5D5771EB,
    0xB6FBE7B4,
    0x39B6473A,
    0xEB89E1AB,
    0x4329EF95,
    0x2FA24E77,
    0x504870D9,
    0x09A18F8E,
    0x8A3BC54C,
    0xD7247F6A,
    0x01596B6E,
    0x4686F736,
    0x92B2C984,
    0x58882776,
    0x3FD1FE72,
    0x748A55E2,
    0xCE56F454,
    0x12704DF4,
    0x437DDD7D,
    0xCAE7FD46,
    0x0B40AF36,
    0x2392C7AC,
    0x75565573,
    0x098EF45B,
    0xE6BD6234,
    0xB2AF5041,
    0xAAF11679,
    0x9837EAC2,
    0x628E100A,
    0x510B3E60,
    0x666C0C6D,
    0x8547D6E5,
    0x8F5BD925,
    0xC08AA363,
    0x5FC97822,
    0x8AE060C5,
    0x7CB2C46A,
    0x552C0D4B,
    0xBDE8630A,
    0xB5DE659A,
    0x3A274B89
    ];

    /// The clock is refused only by what owns it; the weather's state
    /// (a change-over, a script's blend, presets, a held type) never refuses it.
    #[test]
    fn the_clock_gate_passes_in_free_roam_whatever_the_weather_does() {
        // Seen in a test run: "Game's schedule" let go of held #74 (not in
        // the schedule), so the game's own CLEAR_WEATHER_TYPE_PERSIST ->
        // handoff_to_dynamic fell back to a 45 s change-over. The earlier
        // single gate refused every clock request in those 45 s.
        let after_release = Gate { overtime: 52, ..Gate::FREE };
        assert_eq!(after_release.clock(), None, "the clock is free during a change-over");
        assert_eq!(after_release.weather(), Some(Busy::Overtime), "the weather still waits for it");
        // A held type is no condition of either gate (the force index is not read).
        assert_eq!((Gate::FREE.clock(), Gate::FREE.weather()), (None, None));
        let blending = Gate { blend_from: 36, blend_to: 43, ..Gate::FREE };
        assert_eq!(blending.clock(), None);
        assert_eq!(blending.weather(), Some(Busy::ScriptBlend));
        assert_eq!(Gate { blend_from: 36, ..Gate::FREE }.weather(), None, "a blend needs both ends");
        let presets = Gate { presets: 2, ..Gate::FREE };
        assert_eq!(presets.clock(), None);
        assert_eq!(presets.weather(), Some(Busy::Preset));
        // All the weather's conditions at once still leave the clock free.
        let all = Gate { presets: 1, overtime: 12, blend_from: 1, blend_to: 2, ..Gate::FREE };
        assert_eq!(all.clock(), None);
        // The game tests only bit 0 of the two pause bytes.
        assert_eq!(Gate { clock_paused_script: 2, clock_paused_scene: 4, ..Gate::FREE }.clock(), None);
    }

    #[test]
    fn a_mission_or_a_paused_clock_refuses_the_clock() {
        let mission = Gate { mission: 1, ..Gate::FREE };
        assert_eq!(mission.clock(), Some(Busy::Mission));
        assert_eq!(mission.weather(), Some(Busy::Mission));
        let script = Gate { clock_paused_script: 1, ..Gate::FREE };
        assert_eq!(script.clock(), Some(Busy::ClockPaused));
        assert_eq!(script.weather(), None, "a paused clock does not hold the weather");
        let scene = Gate { clock_paused_scene: 1, ..Gate::FREE };
        assert_eq!(scene.clock(), Some(Busy::ClockPaused));
        // The mission is named first when both hold.
        let both = Gate { mission: 1, clock_paused_script: 1, overtime: 3, ..Gate::FREE };
        assert_eq!(both.clock(), Some(Busy::Mission));
        assert_eq!(both.weather(), Some(Busy::Mission));
    }

    #[test]
    fn a_refusal_names_its_condition_and_every_value() {
        let g = Gate { mission: 1, overtime: 52, ..Gate::FREE };
        assert_eq!(
            g.refusal("clock change", Busy::Mission),
            "world: clock change not now: a mission runs (mission flag set) (mission flag 1, clock paused \
             script/scene 0/0, presets 0, change-over #52, script blend #-1/#-1)"
        );
        let g = Gate { clock_paused_script: 1, clock_paused_scene: 0, ..Gate::FREE };
        assert_eq!(
            g.refusal("clock freeze", g.clock().unwrap()),
            "world: clock freeze not now: a script or scene paused the clock (mission flag 0, clock paused \
             script/scene 1/0, presets 0, change-over #-1, script blend #-1/#-1)"
        );
        let g = Gate { overtime: 52, ..Gate::FREE };
        assert_eq!(
            g.refusal("weather change", g.weather().unwrap()),
            "world: weather change not now: a weather change-over runs (mission flag 0, clock paused \
             script/scene 0/0, presets 0, change-over #52, script blend #-1/#-1)"
        );
        // Each reason has its menu text, and they differ.
        let all = [Busy::Mission, Busy::ClockPaused, Busy::Preset, Busy::Overtime, Busy::ScriptBlend];
        for (i, b) in all.iter().enumerate() {
            assert_ne!(larp_core::i18n::english(b.key()), b.key(), "{b:?} has its English text");
            assert_eq!(Busy::from_u32(*b as u32), Some(*b));
            for c in &all[i + 1..] {
                assert_ne!(larp_core::i18n::english(b.key()), larp_core::i18n::english(c.key()));
            }
        }
        assert_eq!(Busy::from_u32(0), None);
    }

    /// In two test runs the menu was shown anew at each change of the
    /// minute read back. A read-back changing at every frame is shown at
    /// most once a second; what the player did is shown at the frame it
    /// changes.
    #[test]
    fn read_back_changes_show_at_most_once_a_second_and_results_at_once() {
        let r = Redraw::new();
        assert!(!r.take(1), "nothing changed");
        // A read-back change at every 16 ms frame for 10 s.
        let mut shown = Vec::new();
        for frame in 0..625u64 {
            let now = 1 + frame * 16;
            r.readback();
            if r.take(now) {
                shown.push(now);
            }
        }
        assert_eq!(shown.len(), 10, "{shown:?}");
        assert!(shown.windows(2).all(|w| w[1] - w[0] >= READBACK_EVERY_MS), "{shown:?}");
        // A change of state or a result at every frame is shown at every frame.
        let last = *shown.last().unwrap();
        for k in 1..=5 {
            r.at_once();
            assert!(r.take(last + k), "at once, {k} ms after a read-back showing");
        }
        // Nothing waiting: nothing shown, however late.
        assert!(!r.take(last + 100_000));
        // A read-back change waiting is shown once its second is over.
        r.readback();
        let late = last + 100_000;
        assert!(r.take(late));
        r.readback();
        assert!(!r.take(late + 999));
        assert!(r.take(late + 1000));
        assert!(!r.take(late + 5000), "shown once");
    }

    #[test]
    fn the_name_table_is_the_titles_weather_xml() {
        assert_eq!(KNOWN_TYPES.len(), LOGGED.len());
        for (i, (k, &h)) in KNOWN_TYPES.iter().zip(LOGGED.iter()).enumerate() {
            assert_eq!(k.hash, h, "#{i} in the logged order");
            if k.season == Season::Mission {
                assert!(k.name.is_empty(), "#{i}: a mission look's name is left out");
            } else {
                assert_eq!(joaat(k.name), h, "#{i} {} hashes to the logged hash", k.name);
            }
            if let Use::AliasOf(to) = k.kept {
                let target = known(to).unwrap_or_else(|| panic!("#{i} {}: alias target known", k.name));
                assert_eq!(target.kept, Use::Offered, "#{i} {} -> {} is offered", k.name, target.name);
            }
        }
        // weather.xml's WeatherTypeIndirectionList, as the title maps it.
        for (from, to) in [
            ("HIGHPRESSURE", "AM_HighPressure"),
            ("SUNNY", "AM_Sunny"),
            ("misty", "AM_misty"),
            ("FOG", "AM_Fog"),
            ("CLOUDS", "AM_clouds"),
            ("OVERCAST", "AM_OVERCAST"),
            ("OVERCASTDARK", "AM_MIXED_HEAVY"),
            ("DRIZZLE", "AM_Drizzle"),
            ("Rain", "AM_Rain"),
            ("Shower", "AM_Shower"),
            ("THUNDER", "AM_Thunder_Storm"),
            ("THUNDERSTORM", "AM_Thunder_Storm"),
            ("HURRICANE", "AM_Hurricane"),
        ] {
            assert_eq!(known(joaat(from)).map(|k| k.kept), Some(Use::AliasOf(joaat(to))), "{from}");
        }
        assert_eq!(known(joaat("HAIL")).map(|k| k.kept), Some(Use::Retired));
        assert_eq!(known(joaat("AM_Hail")), None, "HAIL's target is not in the title");
        assert_eq!(known(joaat("calibration")).map(|k| k.kept), Some(Use::Calibration));
        // Every family has its locale name; all are English here.
        for k in KNOWN_TYPES.iter().filter(|k| k.season != Season::Mission) {
            let key = format!("look.world.weather.name.{}", k.family);
            assert_ne!(larp_core::i18n::english(&key), key, "{} has {key}", k.name);
        }
    }
}
