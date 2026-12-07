//! NVIDIA DLSS 5 neural rendering ("DLSSNR", NGX feature 18,
//! `nvngx_dlssnr.dll`) on DLSS's upscaled picture: opt-in, off by default.
//!
//! On with `LARP_DLSS_NR=1` or the menu's "DLSS 5 neural rendering"
//! (`dlss_nr` in `settings.ini`); its strength (`DLSSNR.Intensity`, 0 to 1,
//! default 1) is `dlss_nr_strength` / `LARP_DLSS_NR_STRENGTH`. Both are
//! taken at the next DLSS dispatch ([`ask`], [`ask_strength`]).
//!
//! The feature is NGX's, made through the driver's NGX core as DLSS Super
//! Resolution is (`crate::dlss`): the core looks for `nvngx_dlssnr.dll` in
//! the folders it was given at init, the program's own, `LARP_DLSS_PATH` (or
//! `dlss\` beside `larp.exe`) and `LARP_DLSS_NR_PATH` ([`folder`]). A folder
//! that holds only `nvngx_dlssnr.dll` changes nothing for Super Resolution:
//! NGX takes `nvngx_dlss.dll` from where it took it before (the driver's
//! models).
//!
//! # The pass ([`record`])
//!
//! Behind a successful DLSS evaluation, in the title's list where the
//! dispatch stands, before the sharpening (`crate::sharpen`): DLSS's output
//! (the title's upscaler output, at the output size) supplies NR's colour.
//! For HDR, a compute pass tone-maps and gamma-encodes it. A second pass
//! applies the model's output relative to the original HDR. For SDR, NR
//! reads the upscaler's output and its result is copied back directly.
//! Depth and motion vectors come from DLSS at render size, with their
//! scale and jitter converted to output pixels. The title's output is
//! returned to the unordered access layout before sharpening.
//!
//! Live: turned off, the next dispatch records nothing of NR and lets the
//! feature and our texture go (each list that used them holds its share
//! until it has run); turned on, the next dispatch makes the feature on its
//! list (the time it took is logged). Enabled at start, it is made at the
//! first DLSS dispatch, the first point with a list and the output's size.
//!
//! A failure (no feature library, not supported, creation or evaluation
//! refused, a format our texture cannot take) is logged once at warn with
//! NGX's result code, and NR stays off until it is turned off and on again:
//! the picture stays DLSS's, untouched.
//!
//! Once a minute, while NR runs, a line at info: its evaluations, the card's
//! time in them (timestamps around each evaluation, read back
//! [`SLOTS`] evaluations later) and the CPU time of the call, and the
//! memory it holds (our texture, and the card memory in use that the
//! feature's making added, as the system counts it).

mod color;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{
    ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, ACCESS_SHADER_RESOURCE, LAYOUT_UNORDERED_ACCESS,
};
use crate::dlss::{Map, Ngx, Params, init_result_text, result_text, succeeded};
use crate::host::HostList;

/// `NVSDK_NGX_Feature` of DLSS neural rendering, as public tools that
/// drive `nvngx_dlssnr.dll` name it (`kNgxFeatureNeuralRendering = 18`).
const NGX_FEATURE_NEURAL_RENDERING: i32 = 18;

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// The card's time is read back this many evaluations after it was taken.
const SLOTS: u32 = 64;

/// How often the measurement line is written.
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// What the card's zone of the evaluation is called (`crate::cardzones`).
const CARD_ZONE: &str = "layer: DLSS 5 neural rendering";

// --- What is asked ---------------------------------------------------------

/// On (1), off (0), or not asked yet ([`UNSET`]: `LARP_DLSS_NR` decides).
static ASKED_ON: AtomicU8 = AtomicU8::new(UNSET);
const UNSET: u8 = 2;
/// The strength asked, an `f32`'s bits (1.0).
static ASKED_STRENGTH: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// Turns NR on or off; taken at the next DLSS dispatch. Off also forgets a
/// failure, so on again tries anew.
pub fn ask(on: bool) {
    let was = ASKED_ON.swap(u8::from(on), Relaxed);
    if !on {
        *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    if was != u8::from(on) {
        tracing::info!(on, strength = strength(), "DLSS NR: {} (taken at the next DLSS frame)", if on { "on" } else { "off" });
    }
}

/// Asks for a strength (`DLSSNR.Intensity`), 0 to 1; taken at the next
/// evaluation.
pub fn ask_strength(strength: f64) {
    ASKED_STRENGTH.store(strength_of(strength).to_bits(), Relaxed);
}

/// Whether NR is asked for: by [`ask`], else by `LARP_DLSS_NR`.
pub fn on() -> bool {
    match ASKED_ON.load(Relaxed) {
        UNSET => {
            static ENV: OnceLock<bool> = OnceLock::new();
            *ENV.get_or_init(|| parse_switch(std::env::var("LARP_DLSS_NR").ok().as_deref()))
        }
        v => v == 1,
    }
}

/// The strength asked for.
pub fn strength() -> f32 {
    f32::from_bits(ASKED_STRENGTH.load(Relaxed))
}

/// A switch's value: on for `1`, `on`, `true`, `yes`; off for anything
/// else or nothing.
fn parse_switch(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

/// A strength from 0 to 1; one that is no number is the default, 1.
fn strength_of(value: f64) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) as f32 } else { 1.0 }
}

// --- Folders ---------------------------------------------------------------

/// `LARP_DLSS_NR_PATH`: a folder NGX is told to look in for feature
/// libraries besides the model folder (`crate::dlss::model_folder`), for
/// `nvngx_dlssnr.dll`. None where it is unset or blank.
pub(crate) fn folder() -> Option<String> {
    std::env::var("LARP_DLSS_NR_PATH").ok().filter(|f| !f.trim().is_empty())
}

/// The folders NGX is given at init (`NVSDK_NGX_FeatureCommonInfo`): the
/// model folder, then NR's where it is another.
pub(crate) fn search_folders(model: Option<String>, nr: Option<String>) -> Vec<String> {
    let norm = |p: &str| {
        p.trim()
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    let mut folders: Vec<String> = model.into_iter().collect();
    if let Some(nr) = nr
        && !folders.iter().any(|f| norm(f) == norm(&nr))
    {
        folders.push(nr);
    }
    folders
}

// --- Pure helpers of the pass ----------------------------------------------

/// The motion vectors' scale to pixels of the output (NR's colour): DLSS's
/// scale (0 is 1, as `crate::dlss` passes it) takes them to render pixels
/// where they are at the render size, to output pixels where they are at
/// the output size (FidelityFX's `DISPLAY_RESOLUTION_MV`).
fn mvec_scale(scale: [f32; 2], render: [u32; 2], output: [u32; 2], at_output: bool) -> [f32; 2] {
    let one = |s: f32| if s == 0.0 { 1.0 } else { s };
    let scale = [one(scale[0]), one(scale[1])];
    if at_output {
        return scale;
    }
    [0, 1].map(|i| scale[i] * output[i] as f32 / render[i].max(1) as f32)
}

/// The jitter, in render pixels, in pixels of the output.
fn jitter_at_output(jitter: [f32; 2], render: [u32; 2], output: [u32; 2]) -> [f32; 2] {
    [0, 1].map(|i| {
        let j = jitter[i] * output[i] as f32 / render[i].max(1) as f32;
        if j.is_finite() { j } else { 0.0 }
    })
}

/// Whether the evaluation of DLSS dispatch `dispatch` restarts NR's
/// history: DLSS restarted its own, NR has none yet (`last` 0), or NR did
/// not evaluate the dispatch before this one.
fn needs_reset(dlss_reset: bool, last: u64, dispatch: u64) -> bool {
    dlss_reset || last == 0 || last.wrapping_add(1) != dispatch
}

/// A typed format of `format`'s group for a typeless one (our texture is
/// written through NR's typed view; a copy between formats of one group is
/// allowed); others as they are.
fn typed(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        f => f,
    }
}

/// Milliseconds between two timestamps of a clock of `frequency` ticks a
/// second; none for a pair that was never written or is out of order.
fn ticks_to_ms(begin: u64, end: u64, frequency: u64) -> Option<f64> {
    (begin != 0 && end > begin && frequency != 0).then(|| (end - begin) as f64 * 1000.0 / frequency as f64)
}

// --- The feature -----------------------------------------------------------

/// An NR feature and its parameter map; released when the last share goes
/// (ours, and each host list's that evaluated it).
struct Feature {
    handle: usize,
    params: usize,
    output: [u32; 2],
    depth_inverted: bool,
    hdr: bool,
    /// The DLSS dispatch last evaluated (0: none).
    last: AtomicU64,
    /// Card memory in use that its making added, as the system counts it.
    bytes: u64,
}

impl Drop for Feature {
    fn drop(&mut self) {
        let Some(ngx) = crate::dlss::ngx() else {
            return;
        };
        let _held = crate::dlss::lock();
        // SAFETY: a handle and a map from the core, used by nothing still
        // to run (every list that evaluated it held a share).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS NR: the feature could not be released");
            }
            (ngx.destroy)(self.params as *mut Params);
        }
        tracing::info!(
            output = format_args!("{}x{}", self.output[0], self.output[1]),
            "DLSS NR: feature released"
        );
    }
}

/// What NR holds while it is on.
#[derive(Default)]
struct Live {
    feature: Option<Arc<Feature>>,
    texture: Option<ID3D12Resource>,
    texture_bytes: u64,
    color: Option<Arc<color::ColorPass>>,
}

// SAFETY: D3D12 objects are free-threaded; the feature's handles are used
// under NGX's lock.
unsafe impl Send for Live {}

static LIVE: Mutex<Live> = Mutex::new(Live {
    feature: None,
    texture: None,
    texture_bytes: 0,
    color: None,
});
/// Whether [`LIVE`] may hold anything (so NR off costs no lock a frame).
static HOLDS: AtomicBool = AtomicBool::new(false);

/// Why NR does not run until it is turned off and on again.
static REFUSED: Mutex<Option<String>> = Mutex::new(None);

fn refuse(why: String) {
    tracing::warn!(
        "DLSS NR: not used until it is turned off and on again; the picture stays DLSS's: {why}"
    );
    *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    let old = std::mem::take(&mut *LIVE.lock().unwrap_or_else(|e| e.into_inner()));
    drop(old);
}

fn refused() -> bool {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// NR off: lets the feature and our texture go (lists that used them hold
/// their shares until they have run).
fn release() {
    if !HOLDS.swap(false, Relaxed) {
        return;
    }
    let old = {
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        if live.feature.is_none() && live.texture.is_none() {
            return;
        }
        std::mem::take(&mut *live)
    };
    drop(old);
    LAST_GPU_US.store(0, Relaxed);
}

/// Our texture for an output of `desc`: the one there is if it fits, else
/// a new one in the unordered access layout.
fn texture(device: &ID3D12Device, live: &mut Live, desc: &D3D12_RESOURCE_DESC) -> Result<ID3D12Resource, String> {
    let format = typed(desc.Format);
    if let Some(t) = &live.texture {
        // SAFETY: a live resource.
        let d = unsafe { t.GetDesc() };
        if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, format) {
            return Ok(t.clone());
        }
    }
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
        return Err(format!("the output is no plain 2D texture ({desc:?})"));
    }
    if !crate::sharpen::usable(device, format) {
        return Err(format!("the output's format {} cannot be stored to by shaders on this host", format.0));
    }
    let made_desc = D3D12_RESOURCE_DESC {
        MipLevels: 1,
        Alignment: 0,
        Format: format,
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..*desc
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture, in the unordered access layout.
    let result = unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &made_desc,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            None,
            &mut made,
        )
    };
    let made = match (result, made) {
        (Ok(()), Some(t)) => t,
        (result, _) => {
            return Err(format!("its output texture ({}x{}, format {}: {result:?})", desc.Width, desc.Height, format.0));
        }
    };
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    // SAFETY: a plain query on a live device.
    let bytes = unsafe { device.GetResourceAllocationInfo(0, &[made_desc]).SizeInBytes };
    tracing::info!(
        size = format_args!("{}x{}", desc.Width, desc.Height),
        format = format.0,
        output_format = desc.Format.0,
        megabytes = bytes as f64 / f64::from(1 << 20),
        "DLSS NR: its output texture made"
    );
    live.texture = Some(made.clone());
    live.texture_bytes = bytes;
    HOLDS.store(true, Relaxed);
    Ok(made)
}

/// The card memory this process has in use, as the system counts it.
fn card_in_use() -> Option<u64> {
    crate::host::host()?.video_memory_groups().map(|g| g[0][1])
}

/// Makes the feature on `list` for an output of `output`.
fn make(
    ngx: &Ngx,
    list: *mut c_void,
    output: [u32; 2],
    depth_inverted: bool,
    hdr: bool,
) -> Result<Feature, String> {
    let _zone = larp_tracy::zone!("DLSS NR: make the feature");
    // What NGX says of the feature before it is made (said once).
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        let mut caps = std::ptr::null_mut();
        // SAFETY: the export; it writes the map's pointer.
        let result = unsafe { (ngx.capability)(&mut caps) };
        if succeeded(result) && !caps.is_null() {
            let map = Map {
                params: caps,
                layout: ngx.layout,
            };
            tracing::info!(
                available = ?map.get_i32(c"DLSSNR.Available"),
                needs_updated_driver = ?map.get_i32(c"DLSSNR.NeedsUpdatedDriver"),
                min_driver = ?(map.get_u32(c"DLSSNR.MinDriverVersionMajor"), map.get_u32(c"DLSSNR.MinDriverVersionMinor")),
                feature_init_result = %init_result_text(map.get_i32(c"DLSSNR.FeatureInitResult")),
                "DLSS NR: NGX's capability parameters (None: not given)"
            );
            // SAFETY: a map from the capability call, which the caller destroys.
            unsafe { (ngx.destroy)(caps) };
        }
    }
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        return Err(format!(
            "allocating a parameter map: {}",
            result_text(result)
        ));
    }
    let map = Map {
        params,
        layout: ngx.layout,
    };
    let [w, h] = output;
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", w);
    map.set_u32(c"Height", h);
    map.set_u32(c"OutWidth", w);
    map.set_u32(c"OutHeight", h);
    // NR runs at one size: colour and output are both the output's. Which
    // pair of names the library reads is not documented; all are set.
    for (width, height) in [
        (c"DLSSNR.Width", c"DLSSNR.Height"),
        (c"DLSSNR.InputWidth", c"DLSSNR.InputHeight"),
        (c"DLSSNR.OutputWidth", c"DLSSNR.OutputHeight"),
        (c"DLSSNR.Output.Width", c"DLSSNR.Output.Height"),
    ] {
        map.set_u32(width, w);
        map.set_u32(height, h);
    }
    map.set_i32(c"DLSSNR.Enabled", 1);
    map.set_i32(c"DLSSNR.Upscaling", 0);
    map.set_f32(c"DLSSNR.Scale", 1.0);
    map.set_f32(c"DLSSNR.ScalingRatio", 1.0);
    map.set_i32(c"DLSSNR.DepthInverted", i32::from(depth_inverted));
    map.set_f32(c"DLSSNR.Intensity", strength());
    if let Some(preset) = std::env::var("LARP_DLSS_NR_PRESET")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
    {
        map.set_u32(c"DLSSNR.Hint.Render.Preset", preset);
    }
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    let before = card_in_use();
    let started = Instant::now();
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(list, NGX_FEATURE_NEURAL_RENDERING, params, &mut handle) };
    let took = started.elapsed();
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        return Err(format!(
            "creating NGX feature {NGX_FEATURE_NEURAL_RENDERING} refused: {} (after {:.1} ms; LARP_DLSS_LOG=1 has NGX say why)",
            result_text(result),
            took.as_secs_f64() * 1000.0
        ));
    }
    let bytes = match (before, card_in_use()) {
        (Some(b), Some(a)) => a.saturating_sub(b),
        _ => 0,
    };
    tracing::info!(
        output = format_args!("{w}x{h}"),
        depth_inverted,
        strength = strength(),
        took_ms = took.as_secs_f64() * 1000.0,
        card_megabytes = bytes as f64 / f64::from(1 << 20),
        "DLSS NR: feature made (NGX feature {NGX_FEATURE_NEURAL_RENDERING})"
    );
    Ok(Feature {
        handle: handle as usize,
        params: params as usize,
        output,
        depth_inverted,
        hdr,
        last: AtomicU64::new(0),
        bytes,
    })
}

// --- Measurement -----------------------------------------------------------

/// Timestamps around evaluations, read back [`SLOTS`] evaluations later.
struct Timer {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    /// The read-back buffer, mapped: two timestamps a slot.
    at: usize,
    frequency: u64,
    next: AtomicU32,
    pending: [AtomicBool; SLOTS as usize],
}

// SAFETY: D3D12 objects are free-threaded; the mapping stays for the process.
unsafe impl Send for Timer {}
// SAFETY: as above.
unsafe impl Sync for Timer {}

fn timer() -> Option<&'static Timer> {
    static TIMER: OnceLock<Option<Timer>> = OnceLock::new();
    TIMER
        .get_or_init(|| {
            let host = crate::host::host()?;
            let (_, frequency) = host.queue_clock(crate::queues::GRAPHICS)?;
            let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: u64::from(SLOTS) * 16,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut heap: Option<ID3D12QueryHeap> = None;
            let mut back: Option<ID3D12Resource> = None;
            let mut at = std::ptr::null_mut();
            // SAFETY: plain object creation; a read-back buffer may stay mapped.
            unsafe {
                host.device
                    .CreateQueryHeap(
                        &D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: SLOTS * 2, NodeMask: 0 },
                        &mut heap,
                    )
                    .ok()?;
                host.device
                    .CreateCommittedResource(&readback, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
                    .ok()?;
                back.as_ref()?.Map(0, None, Some(&mut at)).ok()?;
                // Nothing written yet reads as no time.
                std::ptr::write_bytes(at.cast::<u8>(), 0, (SLOTS * 16) as usize);
            }
            crate::hostmem::committed(crate::hostmem::Pool::Diagnostics, &readback, back.as_ref()?);
            Some(Timer {
                heap: heap?,
                back: back?,
                at: at as usize,
                frequency,
                next: AtomicU32::new(0),
                pending: [const { AtomicBool::new(false) }; SLOTS as usize],
            })
        })
        .as_ref()
}

impl Timer {
    /// A timestamp before the evaluation; the slot it is in. The slot's
    /// last pair, [`SLOTS`] evaluations old, is read first.
    fn begin(&self, list: &ID3D12GraphicsCommandList) -> u32 {
        let slot = self.next.fetch_add(1, Relaxed) % SLOTS;
        if self.pending[slot as usize].swap(false, Relaxed) {
            let at = (self.at as *mut u64).wrapping_add(slot as usize * 2);
            // SAFETY: the mapped buffer, two values a slot; zeroed after
            // reading so a pair never resolved reads as no time.
            let (b, e) = unsafe { (at.read_volatile(), at.add(1).read_volatile()) };
            unsafe {
                at.write_volatile(0);
                at.add(1).write_volatile(0);
            }
            if let Some(ms) = ticks_to_ms(b, e, self.frequency) {
                stats().gpu(ms);
            }
        }
        // SAFETY: an open list and our heap.
        unsafe { list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, slot * 2) };
        slot
    }

    /// A timestamp after the evaluation, and both into the read-back buffer.
    fn end(&self, list: &ID3D12GraphicsCommandList, slot: u32) {
        // SAFETY: an open list, our heap and buffer (in the copy destination
        // state for its life).
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, slot * 2 + 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, slot * 2, 2, &self.back, u64::from(slot) * 16);
        }
        self.pending[slot as usize].store(true, Relaxed);
    }
}

/// What was measured since the last line.
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    evaluations: u64,
    gpu_ms: f64,
    gpu_count: u64,
    gpu_max: f64,
    cpu_ms: f64,
    cpu_max: f64,
}

/// The card's time of an evaluation in the last line, microseconds (for
/// the menu; 0: none yet).
static LAST_GPU_US: AtomicU64 = AtomicU64::new(0);

struct StatsCell(Mutex<Stats>);

fn stats() -> &'static StatsCell {
    static STATS: OnceLock<StatsCell> = OnceLock::new();
    STATS.get_or_init(|| StatsCell(Mutex::new(Stats::default())))
}

impl StatsCell {
    fn gpu(&self, ms: f64) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.gpu_ms += ms;
        s.gpu_count += 1;
        s.gpu_max = s.gpu_max.max(ms);
    }

    /// An evaluation's CPU time; the minute's line where one is due.
    fn evaluated(&self, cpu_ms: f64, output: [u32; 2], bytes: [u64; 2]) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.evaluations += 1;
        s.cpu_ms += cpu_ms;
        s.cpu_max = s.cpu_max.max(cpu_ms);
        let since = *s.since.get_or_insert_with(Instant::now);
        if since.elapsed() < REPORT_EVERY {
            return;
        }
        let gpu_avg = (s.gpu_count != 0).then(|| s.gpu_ms / s.gpu_count as f64);
        LAST_GPU_US.store(gpu_avg.map_or(0, |ms| (ms * 1000.0) as u64), Relaxed);
        tracing::info!(
            evaluations = s.evaluations,
            gpu_ms_avg = gpu_avg.map_or("none read".to_owned(), |ms| format!("{ms:.3}")),
            gpu_ms_max = format_args!("{:.3}", s.gpu_max),
            gpu_samples = s.gpu_count,
            cpu_ms_avg = format_args!("{:.3}", s.cpu_ms / s.evaluations as f64),
            cpu_ms_max = format_args!("{:.3}", s.cpu_max),
            output = format_args!("{}x{}", output[0], output[1]),
            strength = strength(),
            texture_mb = format_args!("{:.1}", bytes[0] as f64 / f64::from(1 << 20)),
            feature_mb = format_args!("{:.1}", bytes[1] as f64 / f64::from(1 << 20)),
            "DLSS NR: the last minute (card time from timestamps around each evaluation; feature_mb is the card \
             memory in use its making added)"
        );
        *s = Stats { since: Some(Instant::now()), ..Stats::default() };
    }
}

// --- The pass --------------------------------------------------------------

/// What DLSS evaluated with, for NR behind it.
pub(crate) struct Inputs {
    /// The host copy of the title's output, DLSS's picture (unordered
    /// access layout).
    pub(crate) out: *mut c_void,
    /// The host copies of depth and motion vectors DLSS got (shader
    /// resource layout).
    pub(crate) depth: *mut c_void,
    pub(crate) vectors: *mut c_void,
    pub(crate) render: [u32; 2],
    pub(crate) output: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) dispatch: u64,
    pub(crate) depth_inverted: bool,
    pub(crate) vectors_at_output: bool,
    /// DLSS's picture is linear and scene-referred (FidelityFX's HDR flag).
    pub(crate) hdr: bool,
    pub(crate) pre_exposure: f32,
}

/// Whether NR is given DLSS's jitter (`LARP_DLSS_NR_JITTER=1`): its colour,
/// DLSS's picture, has none, and the public tools that drive the library
/// give none; depth and motion vectors are the jittered render's.
fn jitter_given() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_switch(std::env::var("LARP_DLSS_NR_JITTER").ok().as_deref()))
}

/// A DLSS evaluation succeeded in `list`: NR behind it where it is on
/// (module comment). The title's state is set again by its next draw or
/// dispatch.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, ngx: &Ngx, i: &Inputs) {
    if !on() {
        release();
        return;
    }
    if refused() || i.output[0] == 0 || i.output[1] == 0 {
        return;
    }
    let _zone = larp_tracy::zone!("DLSS NR: evaluate");
    let Some(host) = crate::host::host() else {
        return;
    };
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let Some(out) = (unsafe { ID3D12Resource::from_raw_borrowed(&i.out) }) else {
        return;
    };
    // SAFETY: a live resource.
    let desc = unsafe { out.GetDesc() };
    let width = i.output[0].min(desc.Width as u32);
    let height = i.output[1].min(desc.Height);
    let raw = list.list.as_raw();
    let (texture, feature, made_here, bytes, color) = {
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        let texture = match texture(&host.device, &mut live, &desc) {
            Ok(t) => t,
            Err(why) => {
                drop(live);
                refuse(why);
                return;
            }
        };
        let color = if i.hdr {
            if !live
                .color
                .as_ref()
                .is_some_and(|pass| pass.matches(out, &texture))
            {
                match color::ColorPass::new(&host.device, out, &texture, typed(desc.Format), live.color.as_deref()) {
                    Ok(pass) => live.color = Some(Arc::new(pass)),
                    Err(why) => {
                        drop(live);
                        refuse(format!("setting up HDR color conversion: {why}"));
                        return;
                    }
                }
            }
            live.color.clone()
        } else {
            live.color = None;
            None
        };
        let fits = live.feature.as_ref().is_some_and(|f| {
            f.output == [width, height] && f.depth_inverted == i.depth_inverted && f.hdr == i.hdr
        });
        let mut made_here = false;
        if !fits {
            let old = live.feature.take();
            made_here = true;
            crate::cardzones::own(list, CARD_ZONE);
            let made = {
                let _held = crate::dlss::lock();
                make(ngx, raw, [width, height], i.depth_inverted, i.hdr)
            };
            if made.is_ok() {
                tracing::info!(
                    render = format_args!("{}x{}", i.render[0], i.render[1]),
                    output_texture =
                        format_args!("{}x{}, format {}", desc.Width, desc.Height, desc.Format.0),
                    hdr = i.hdr,
                    depth_inverted = i.depth_inverted,
                    vectors_at_output = i.vectors_at_output,
                    jitter_given = jitter_given(),
                    "DLSS NR: inputs: DLSS's picture as colour{}; depth and motion vectors at the render size",
                    if i.hdr {
                        " (tone-mapped for NR and restored to HDR after evaluation)"
                    } else {
                        ""
                    }
                );
            }
            match made {
                Ok(f) => live.feature = Some(Arc::new(f)),
                Err(why) => {
                    drop(live);
                    drop(old);
                    // NGX's creation may have recorded into the list.
                    state.after_foreign(list);
                    refuse(why);
                    return;
                }
            }
            drop(old);
        }
        let feature = live.feature.clone().expect("made or kept above");
        let bytes = [live.texture_bytes, feature.bytes];
        (texture, feature, made_here, bytes, color)
    };
    if made_here {
        state.after_foreign(list);
    }
    let map = Map {
        params: feature.params as *mut Params,
        layout: ngx.layout,
    };
    let reset = needs_reset(i.reset, feature.last.load(Relaxed), i.dispatch);
    let scale = mvec_scale(
        i.vectors_scale,
        i.render,
        [width, height],
        i.vectors_at_output,
    );
    let jitter = if jitter_given() {
        jitter_at_output(i.jitter, i.render, [width, height])
    } else {
        [0.0; 2]
    };
    let l = &list.list;
    crate::cardzones::own(list, CARD_ZONE);
    let exposure = if i.pre_exposure.is_finite() && i.pre_exposure > 0.0 {
        i.pre_exposure.recip().clamp(0.01, 100.0)
    } else {
        1.0
    };
    let nr_input = if let Some(pass) = &color {
        list.hold(Box::new(pass.clone()));
        pass.dispatch(l, [width, height], exposure, false);
        &pass.encoded
    } else {
        out
    };
    let [out_read, out_read_back] = crate::barriers::around(
        nr_input,
        FIRST,
        LAYOUT_UNORDERED_ACCESS,
        ACCESS_SHADER_RESOURCE,
    );
    crate::barriers::record_textures(l, &[out_read]);
    let timer = timer();
    let slot = timer.map(|t| t.begin(l));
    let started = Instant::now();
    let result = {
        let _held = crate::dlss::lock();
        map.set_resource(c"DLSSNR.Color", nr_input.as_raw());
        map.set_resource(c"DLSSNR.Depth", i.depth);
        map.set_resource(c"DLSSNR.MVec", i.vectors);
        map.set_resource(c"DLSSNR.Output", texture.as_raw());
        for (name, value) in [
            (c"DLSSNR.ColorSubrectBaseX", 0),
            (c"DLSSNR.ColorSubrectBaseY", 0),
            (c"DLSSNR.ColorSubrectWidth", width),
            (c"DLSSNR.ColorSubrectHeight", height),
            (c"DLSSNR.DepthSubrectBaseX", 0),
            (c"DLSSNR.DepthSubrectBaseY", 0),
            (c"DLSSNR.MVecSubrectBaseX", 0),
            (c"DLSSNR.MVecSubrectBaseY", 0),
            (c"DLSSNR.OutputSubrectBaseX", 0),
            (c"DLSSNR.OutputSubrectBaseY", 0),
        ] {
            map.set_u32(name, value);
        }
        map.set_i32(c"DLSSNR.Enabled", 1);
        map.set_i32(c"DLSSNR.DepthInverted", i32::from(i.depth_inverted));
        map.set_f32(c"DLSSNR.MVecScaleX", scale[0]);
        map.set_f32(c"DLSSNR.MVecScaleY", scale[1]);
        map.set_f32(c"DLSSNR.JitterOffsetX", jitter[0]);
        map.set_f32(c"DLSSNR.JitterOffsetY", jitter[1]);
        map.set_f32(c"DLSSNR.Intensity", strength());
        map.set_i32(c"DLSSNR.Reset", i32::from(reset));
        // SAFETY: an open host list, a live feature and its map; the
        // resources are live through the list's run (the title's, and ours,
        // which the list keeps).
        unsafe {
            (ngx.evaluate)(
                raw,
                feature.handle as *const c_void,
                map.params,
                std::ptr::null(),
            )
        }
    };
    let cpu_ms = started.elapsed().as_secs_f64() * 1000.0;
    if let (Some(t), Some(slot)) = (timer, slot) {
        t.end(l, slot);
    }
    // NGX left the list in a state of its own.
    state.after_foreign(list);
    list.keep(&texture);
    list.hold(Box::new(feature.clone()));
    crate::barriers::record_textures(l, &[out_read_back]);
    if !succeeded(result) {
        // The title's output keeps DLSS's picture: nothing is copied.
        refuse(format!("evaluating: {}", result_text(result)));
        return;
    }
    if let Some(pass) = &color {
        pass.dispatch(l, [width, height], exposure, true);
        state.after_foreign(list);
    } else {
        // SDR NR's picture into the title's output.
        let [out_there, out_back] =
            crate::barriers::around(out, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_DEST);
        let [ours_there, ours_back] =
            crate::barriers::around(&texture, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_SOURCE);
        let location = |t: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(t) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let region = D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        crate::barriers::record_textures(l, &[out_there, ours_there]);
        // SAFETY: an open list; both textures live (the title's, ours kept by
        // the list), of one format group, the region inside both.
        unsafe { l.CopyTextureRegion(&location(out), 0, 0, 0, &location(&texture), Some(&region)) };
        crate::barriers::record_textures(l, &[out_back, ours_back]);
    }
    feature.last.store(i.dispatch, Relaxed);
    stats().evaluated(cpu_ms, [width, height], bytes);
    if reset {
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Relaxed) < 3 {
            tracing::info!(
                dispatch = i.dispatch,
                "DLSS NR: history restarted (said 3 times at most)"
            );
        }
    }
}

/// Version 1 of the control exported to the ReShade add-on.
/// Keep the numeric values in sync with tools/reshade-nr/larp_nr.cpp.
pub fn addon_control(operation: u32) -> u32 {
    match operation {
        0 => {}
        1 => ask(true),
        2 => ask(false),
        _ => return u32::MAX,
    }
    if !on() {
        return 0;
    }
    if crate::dlss::upscaler() != crate::dlss::DLSS {
        return 1;
    }
    if refused() {
        return 3;
    }
    let live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    if live.feature.as_ref().is_some_and(|feature| feature.last.load(Relaxed) != 0) {
        return 4;
    }
    2
}

/// For the settings menu: how NR stands.
pub fn status() -> String {
    if !on() {
        return "Off.".to_owned();
    }
    if let Some(why) = REFUSED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return format!("Not running: {why}. Turn it off and on to try again.");
    }
    if crate::dlss::upscaler() != crate::dlss::DLSS {
        return "Runs only behind DLSS, which does not upscale now.".to_owned();
    }
    let live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    match live.feature.as_ref() {
        Some(f) => match LAST_GPU_US.load(Relaxed) {
            0 => format!("On at {}x{}.", f.output[0], f.output[1]),
            us => format!("On at {}x{}, {:.2} ms a frame on the card.", f.output[0], f.output[1], us as f64 / 1000.0),
        },
        None => "On; made at the next DLSS frame.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_on_only_for_its_on_words() {
        for on in ["1", "on", " ON ", "true", "Yes"] {
            assert!(parse_switch(Some(on)), "{on:?}");
        }
        for off in ["0", "off", "", "2", "enable"] {
            assert!(!parse_switch(Some(off)), "{off:?}");
        }
        assert!(!parse_switch(None));
    }

    #[test]
    fn a_strength_is_clamped_to_0_to_1_and_no_number_is_the_default() {
        assert_eq!(strength_of(0.5), 0.5);
        assert_eq!(strength_of(-1.0), 0.0);
        assert_eq!(strength_of(3.0), 1.0);
        assert_eq!(strength_of(f64::NAN), 1.0);
        assert_eq!(strength_of(f64::INFINITY), 1.0);
    }

    #[test]
    fn the_nr_folder_is_searched_after_the_model_folder_once() {
        let m = Some(r"C:\a\dlss".to_owned());
        assert_eq!(search_folders(None, None), Vec::<String>::new());
        assert_eq!(search_folders(m.clone(), None), vec![r"C:\a\dlss".to_owned()]);
        assert_eq!(search_folders(None, Some(r"E:\nr".to_owned())), vec![r"E:\nr".to_owned()]);
        assert_eq!(
            search_folders(m.clone(), Some(r"E:\nr".to_owned())),
            vec![r"C:\a\dlss".to_owned(), r"E:\nr".to_owned()]
        );
        // The same folder, written otherwise, is not given twice.
        assert_eq!(search_folders(m, Some("c:/A/dlss/".to_owned())), vec![r"C:\a\dlss".to_owned()]);
    }

    #[test]
    fn motion_vectors_are_scaled_to_output_pixels() {
        // Render-size vectors: DLSS's scale times output over render.
        assert_eq!(mvec_scale([1.0, 1.0], [1280, 720], [2560, 1440], false), [2.0, 2.0]);
        assert_eq!(mvec_scale([-640.0, 360.0], [1280, 720], [2560, 1440], false), [-1280.0, 720.0]);
        // 0 is 1, as DLSS gets it.
        assert_eq!(mvec_scale([0.0, 0.0], [1280, 720], [1920, 1080], false), [1.5, 1.5]);
        // Output-size vectors keep DLSS's scale.
        assert_eq!(mvec_scale([3.0, 4.0], [1280, 720], [2560, 1440], true), [3.0, 4.0]);
        // No render size never divides by 0.
        assert!(mvec_scale([1.0, 1.0], [0, 0], [2560, 1440], false).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn jitter_is_taken_to_output_pixels() {
        assert_eq!(jitter_at_output([0.25, -0.5], [1280, 720], [2560, 1440]), [0.5, -1.0]);
        assert_eq!(jitter_at_output([f32::NAN, 0.5], [1280, 720], [1280, 720]), [0.0, 0.5]);
    }

    #[test]
    fn history_restarts_on_a_dlss_reset_a_new_feature_or_a_missed_dispatch() {
        assert!(needs_reset(false, 0, 1));
        assert!(!needs_reset(false, 1, 2));
        assert!(needs_reset(true, 1, 2));
        assert!(needs_reset(false, 1, 3));
        assert!(!needs_reset(false, u64::MAX, 0));
    }

    #[test]
    fn typeless_outputs_get_a_typed_texture_of_their_group() {
        assert_eq!(typed(DXGI_FORMAT_R16G16B16A16_TYPELESS), DXGI_FORMAT_R16G16B16A16_FLOAT);
        assert_eq!(typed(DXGI_FORMAT_R10G10B10A2_TYPELESS), DXGI_FORMAT_R10G10B10A2_UNORM);
        assert_eq!(typed(DXGI_FORMAT_R11G11B10_FLOAT), DXGI_FORMAT_R11G11B10_FLOAT);
        assert_eq!(typed(DXGI_FORMAT_R16G16B16A16_FLOAT), DXGI_FORMAT_R16G16B16A16_FLOAT);
    }

    #[test]
    fn timestamps_give_milliseconds_only_for_a_written_pair_in_order() {
        assert_eq!(ticks_to_ms(1_000, 11_000, 10_000_000), Some(1.0));
        assert_eq!(ticks_to_ms(0, 11_000, 10_000_000), None);
        assert_eq!(ticks_to_ms(11_000, 1_000, 10_000_000), None);
        assert_eq!(ticks_to_ms(1_000, 11_000, 0), None);
    }
}
