//! Every option the launcher shows, the presets, and how a set of values becomes the
//! environment and the command line of `larp.exe run`.
//!
//! Each option is a real `LARP_*` variable (or `run` argument) read by this tree's source;
//! the file and function that read it are named in `src` of each entry. A value of `None`
//! means "not set": larp's own default, or what the F10 menu saved in `settings.ini`
//! (an environment variable wins over the menu).

use std::collections::BTreeMap;

/// The values of the options, by option id (`LARP_*` name or `--argument`). Absent = not set.
pub type Values = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Performance,
    Upscaling,
    Display,
    NeuralRendering,
    Controls,
    Picture,
    Memory,
    Advanced,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Performance,
        Group::Upscaling,
        Group::Display,
        Group::NeuralRendering,
        Group::Controls,
        Group::Picture,
        Group::Memory,
        Group::Advanced,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Performance => "Performance & stutter",
            Group::Upscaling => "Upscaling & frame generation",
            Group::Display => "Display & HDR",
            Group::NeuralRendering => "DLSS 5 Neural Rendering",
            Group::Controls => "Controls",
            Group::Picture => "Picture & world",
            Group::Memory => "Memory & quality",
            Group::Advanced => "Advanced & diagnostics",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Group::Performance => "Our pipeline fixes: fewer shader hitches and freezes while you drive.",
            Group::Upscaling => "Render smaller, upscale, and generate frames in between.",
            Group::Display => "Output size, window mode, frame cap and HDR10.",
            Group::NeuralRendering => "NVIDIA's DLSS 5 neural look, with your own local runtime DLL.",
            Group::Controls => "Input mode and on-screen button icons.",
            Group::Picture => "Film look and the weather fixes.",
            Group::Memory => "Our memory fixes (on by default) and knobs that cut video and system memory for weaker PCs.",
            Group::Advanced => "Logging, overlays and fallbacks. Leave these alone unless asked.",
        }
    }
}

/// How the value is chosen in the UI.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// On/off. `on`/`off` are the values written; `None` = not set.
    Switch { on: Option<&'static str>, off: Option<&'static str> },
    /// One of a list: (label, value). The entry with value `None` means not set.
    Choice(&'static [(&'static str, Option<&'static str>)]),
    /// A number on a slider; `unset` is the label of the not-set state (a chip beside it).
    Number { min: f64, max: f64, step: f64, decimals: usize, unit: &'static str, unset: &'static str },
    /// A file or folder.
    Path { folder: bool },
}

/// Where the value goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sink {
    Env,
    /// An argument of `larp.exe run`, written as `<id> <value>`.
    Arg,
}

#[derive(Clone, Copy, Debug)]
pub struct Opt {
    /// The variable name (`LARP_*`) or the argument (`--console`).
    pub id: &'static str,
    pub sink: Sink,
    pub group: Group,
    pub label: &'static str,
    /// One line: what it does, what it costs, the value we recommend.
    pub what: &'static str,
    pub cost: &'static str,
    pub rec: &'static str,
    pub kind: Kind,
    /// The option only has an effect when this other option is set.
    pub needs: Option<&'static str>,
    /// Machine-specific (paths): kept out of presets and profiles.
    pub machine: bool,
    /// Only read by builds that carry it (not this tree yet).
    pub preview: bool,
    /// The source file(s) that read it, for the record.
    pub src: &'static str,
}

const fn opt(id: &'static str, group: Group, label: &'static str, kind: Kind) -> Opt {
    Opt {
        id,
        sink: Sink::Env,
        group,
        label,
        what: "",
        cost: "",
        rec: "",
        kind,
        needs: None,
        machine: false,
        preview: false,
        src: "",
    }
}

const ON1: Kind = Kind::Switch { on: Some("1"), off: None };

macro_rules! o {
    ($id:literal, $g:ident, $label:literal, $kind:expr, what=$what:literal, cost=$cost:literal, rec=$rec:literal, src=$src:literal $(, $f:ident = $v:expr)* $(,)?) => {{
        #[allow(unused_mut)]
        let mut x = opt($id, Group::$g, $label, $kind);
        x.what = $what;
        x.cost = $cost;
        x.rec = $rec;
        x.src = $src;
        $( x.$f = $v; )*
        x
    }};
}

/// Every option, in display order.
pub static OPTIONS: &[Opt] = &[
    // ---------------------------------------------------------------- performance
    o!("LARP_PIPELINE_WAIT_MS", Performance, "Pipeline wait budget",
        Kind::Number { min: 1.0, max: 16.0, step: 1.0, decimals: 0, unit: "ms", unset: "Off" },
        what = "Per-frame time a draw may wait for its pipeline; past it the draw is skipped instead of freezing the frame.",
        cost = "Up to this many ms per frame while pipelines are still compiling; none once they are made.",
        rec = "8 ms (our play value).",
        src = "crates/larp-gpu/src/pipeline/make.rs pipeline_wait_budget"),
    o!("LARP_PIPELINE_DROP_GRACE_MS", Performance, "Pipeline drop grace",
        Kind::Number { min: 100.0, max: 3000.0, step: 100.0, decimals: 0, unit: "ms", unset: "Off" },
        what = "A pipeline skipped once may be skipped again for this window instead of then waiting in full (our fix, ex-PR #942).",
        cost = "A missing effect can show for a moment while its pipeline compiles.",
        rec = "1500 ms. Needs the wait budget.",
        src = "crates/larp-gpu/src/pipeline/make.rs drop_grace",
        needs = Some("LARP_PIPELINE_WAIT_MS")),
    o!("LARP_PSO_PRECOMPILE", Performance, "Driver precompile",
        Kind::Choice(&[("Off", None), ("Auto", Some("auto")), ("Always", Some("1"))]),
        what = "Has the driver compile every known pipeline during the menu hold, so they are ready in play (our PR #966).",
        cost = "A longer menu hold on the first start after a driver or build change.",
        rec = "Always on NVIDIA; Auto elsewhere.",
        src = "crates/larp-gpu/src/pipeline/blobs.rs precompile_mode"),
    o!("LARP_PSO_PRIME", Performance, "Pipeline priming",
        Kind::Switch { on: None, off: Some("0") },
        what = "Binds each new pipeline once on a throwaway list, so the driver's first-use work is off the recording threads.",
        cost = "Negligible.",
        rec = "On (default).",
        src = "crates/larp-gpu/src/prime.rs"),
    o!("LARP_KEEP_WORLD_LOAD", Performance, "Keep world-load pipelines",
        Kind::Switch { on: Some("1"), off: None },
        what = "Keeps the pipelines the game makes while the world loads, instead of making them again at the first frames.",
        cost = "Some more system RAM for the pipelines kept.",
        rec = "On with 16 GB+ RAM.",
        src = "crates/larp-gpu/src/pipeline/make.rs keep_world_load"),
    o!("LARP_QUAD_PREWARM", Performance, "Prewarm fade-in variants",
        ON1,
        what = "Also prewarms the dithered fade-in variant of every pipeline, so objects fading in never wait.",
        cost = "More pipelines to compile at the menu hold and keep in RAM.",
        rec = "On for strong PCs; off on 8 GB cards or 16 GB RAM.",
        src = "crates/larp-gpu/src/pipeline/make.rs parse_quad_prewarm"),
    o!("LARP_KEEP_DRAWN_PIPELINES", Performance, "Keep drawn pipelines in RAM",
        Kind::Switch { on: None, off: Some("0") },
        what = "Keeps the pipelines earlier runs actually drew resident at start, against first-use hitches.",
        cost = "System RAM; pauses itself below 4 GB commit headroom.",
        rec = "On (default); off with 16 GB RAM or less.",
        src = "crates/larp-gpu/src/pipeline/make.rs parse_keep_drawn_pipelines"),
    o!("LARP_PRELOAD_THREADS", Performance, "Compile threads",
        Kind::Choice(&[("Auto", None), ("Low", Some("low")), ("Medium", Some("medium")), ("High", Some("high")), ("Max", Some("max"))]),
        what = "Worker threads for background shader and pipeline compilation.",
        cost = "More threads finish sooner but use more CPU and RAM while they work.",
        rec = "Auto (sized by your CPU and RAM).",
        src = "crates/larp-gpu/src/pipeline/make.rs (LARP_PRELOAD_THREADS)"),
    // ---------------------------------------------------------------- upscaling & FG
    o!("LARP_UPSCALER", Upscaling, "Upscaler",
        Kind::Choice(&[("F10 / auto", None), ("DLSS", Some("dlss")), ("FSR", Some("fsr")), ("DittoSR", Some("dittosr")), ("Off", Some("off"))]),
        what = "What upscales the picture. Auto: DLSS where ready, else FSR.",
        cost = "None by itself; the render scale sets the cost.",
        rec = "DLSS on NVIDIA RTX, FSR elsewhere.",
        src = "crates/larp-game/src/settings.rs (upscaler)"),
    o!("LARP_UPSCALER_SCALE", Upscaling, "Render scale",
        Kind::Choice(&[
            ("F10 / default", None),
            ("Native 1.0", Some("1.0")),
            ("Ultra quality 0.77", Some("0.77")),
            ("Quality 0.667", Some("0.667")),
            ("Balanced 0.58", Some("0.58")),
            ("Performance 0.5", Some("0.5")),
            ("Ultra perf. 0.333", Some("0.333")),
        ]),
        what = "Render size per side before upscaling.",
        cost = "GPU time and VRAM grow with the square of the scale.",
        rec = "Quality 0.667 on RTX 40/50 at 4K; Performance 0.5 on 8 GB cards.",
        src = "crates/larp-hle/src/settings.rs env (UpscalerScale)"),
    o!("LARP_SHARPENING", Upscaling, "Sharpening",
        Kind::Number { min: 0.0, max: 1.0, step: 0.05, decimals: 2, unit: "", unset: "F10" },
        what = "Sharpens the upscaled picture (FSR's own, or NVIDIA Image Scaling under DLSS).",
        cost = "Tiny GPU cost.",
        rec = "Off or 0.2-0.3 to taste.",
        src = "crates/larp-game/src/settings.rs (upscaler_sharpening)"),
    o!("LARP_DLSS_PRESET", Upscaling, "DLSS model preset",
        Kind::Choice(&[("Default (M)", None), ("K", Some("K")), ("L", Some("L")), ("M", Some("M"))]),
        what = "Which DLSS transformer model NGX is asked for.",
        cost = "L is heavier than K/M.",
        rec = "Default.",
        src = "crates/larp-gpu/src/dlss.rs"),
    o!("LARP_FRAME_GENERATION", Upscaling, "Frame generation",
        Kind::Choice(&[("F10", None), ("Off", Some("off")), ("2x", Some("2x")), ("3x", Some("3x")), ("4x", Some("4x"))]),
        what = "Pictures generated between the game's frames. Needs an upscaler.",
        cost = "Some VRAM and a little latency; 3x/4x need RTX 50 for DLSS.",
        rec = "2x on RTX 40/50.",
        src = "crates/larp-game/src/settings.rs (frame_generation)"),
    o!("LARP_FRAME_GENERATOR", Upscaling, "Frame generator",
        Kind::Choice(&[("Auto", None), ("DLSS", Some("dlss")), ("FSR", Some("fsr")), ("MVFG", Some("mvfg")), ("Ditto", Some("ditto"))]),
        what = "What generates the frames. A named one is not swapped when it fails.",
        cost = "-",
        rec = "DLSS on RTX 40/50, else Auto.",
        src = "crates/larp-game/src/settings.rs, crates/larp-gpu/src/dlssfg.rs"),
    o!("LARP_FG_BACKEND", Upscaling, "DLSS-G backend",
        Kind::Choice(&[("NGX (default)", None), ("Streamline", Some("streamline"))]),
        what = "NGX is larp's own path; Streamline loads NVIDIA's interposer (needs bin\\streamline).",
        cost = "-",
        rec = "Streamline (our play value) when its files are present.",
        src = "crates/larp-gpu/src/host.rs, slfg.rs"),
    o!("LARP_REFLEX", Upscaling, "NVIDIA Reflex",
        Kind::Choice(&[("F10", None), ("Off", Some("off")), ("On", Some("on")), ("Boost", Some("boost"))]),
        what = "Starts each game tick as late as the card can take the frame: lower latency.",
        cost = "Boost holds the GPU at its top clock (power).",
        rec = "On.",
        src = "crates/larp-game/src/settings.rs (reflex)"),
    // ---------------------------------------------------------------- display
    o!("LARP_RESOLUTION", Display, "Output size",
        Kind::Choice(&[
            ("F10 / game default", None),
            ("3840 x 2160", Some("3840x2160")),
            ("3440 x 1440", Some("3440x1440")),
            ("2560 x 1440", Some("2560x1440")),
            ("1920 x 1080", Some("1920x1080")),
            ("1664 x 936", Some("1664x936")),
            ("1280 x 720", Some("1280x720")),
        ]),
        what = "The game's output size at start (below 4K also lowers Series X VRAM use).",
        cost = "Bigger = more VRAM and GPU time.",
        rec = "Your monitor's size; 1080p on 8 GB cards.",
        src = "crates/larp-hle/src/settings.rs, crates/larp-gpu/src/host.rs"),
    o!("LARP_DISPLAY_MODE", Display, "Window mode",
        Kind::Choice(&[("F10 / windowed", None), ("Borderless", Some("borderless"))]),
        what = "Borderless covers the monitor without a frame.",
        cost = "-",
        rec = "Borderless.",
        src = "crates/larp-gpu/src/host.rs, apps/larp/src/run.rs"),
    o!("LARP_FRAME_RATE", Display, "Frame-rate cap",
        Kind::Choice(&[("F10 / game", None), ("30", Some("30")), ("40", Some("40")), ("60", Some("60")), ("120", Some("120")), ("Uncapped", Some("1000"))]),
        what = "The frame interval the game aims for.",
        cost = "Higher = more CPU and GPU work.",
        rec = "Uncapped (1000) with frame generation and VRR.",
        src = "crates/larp-game/src/settings.rs (frame_rate)"),
    o!("LARP_HDR", Display, "HDR10",
        ON1,
        what = "Native HDR10 output when Windows HDR is on.",
        cost = "Negligible.",
        rec = "On if your display does HDR.",
        src = "crates/larp-gpu/src/hdr.rs"),
    o!("LARP_HDR_PAPER_WHITE", Display, "HDR paper white",
        Kind::Number { min: 80.0, max: 500.0, step: 10.0, decimals: 0, unit: "nits", unset: "150" },
        what = "HUD and menu brightness in HDR.",
        cost = "-",
        rec = "150-200 nits.",
        src = "crates/larp-gpu/src/hdr.rs",
        needs = Some("LARP_HDR")),
    o!("LARP_HDR_MAX_NITS", Display, "HDR peak brightness",
        Kind::Number { min: 200.0, max: 10000.0, step: 50.0, decimals: 0, unit: "nits", unset: "Display" },
        what = "Overrides the display peak the game is told; unset uses the display's own (EDID).",
        cost = "-",
        rec = "Display (unset) unless highlights clip.",
        src = "crates/larp-gpu/src/hdr.rs",
        needs = Some("LARP_HDR")),
    o!("LARP_SKIP_INTRO", Display, "Skip intro movie",
        ON1,
        what = "Goes straight to the menu, skipping the first intro movie.",
        cost = "-",
        rec = "On.",
        src = "crates/larp-hle/src/modules/bink.rs, apps/larp/src/run.rs"),
    // ---------------------------------------------------------------- DLSS 5 NR
    o!("LARP_DLSS_NR", NeuralRendering, "DLSS 5 Neural Rendering",
        Kind::Choice(&[("F10 / dlss5.ini", None), ("Off", Some("0")), ("On", Some("1"))]),
        what = "NVIDIA DLSS 5 NR after tonemapping, before HUD and FG. Look and strength are set in F10 (saved).",
        cost = "Several ms of GPU time per frame and some VRAM; RTX 40/50 only.",
        rec = "On for RTX 40/50 with a local runtime; off on 8 GB cards.",
        src = "crates/larp-gpu/src/dlssnr/config.rs"),
    o!("LARP_DLSS_NR_PATH", NeuralRendering, "NR runtime (nvngx_dlssnr.dll)",
        Kind::Path { folder: false },
        what = "Your own local nvngx_dlssnr.dll file or folder (never downloaded; SHA-256 checked).",
        cost = "-",
        rec = "Leave empty to use the local search paths.",
        src = "crates/larp-gpu/src/dlssnr/runtime.rs, config.rs",
        machine = true),
    // ---------------------------------------------------------------- controls
    o!("LARP_CONTROLS", Controls, "Input mode",
        Kind::Choice(&[("F10 / auto", None), ("Mouse & keyboard", Some("mnk")), ("Gamepad", Some("pad"))]),
        what = "Auto uses mouse & keyboard until a pad is used; Gamepad frees the mouse.",
        cost = "-",
        rec = "Auto.",
        src = "crates/larp-hle/src/settings/extra.rs, apps/larp/src/run.rs menu_choices"),
    o!("LARP_PROMPTS", Controls, "Button prompts",
        Kind::Choice(&[("F10 / auto", None), ("Xbox", Some("xbox")), ("PlayStation", Some("playstation")), ("Key caps", Some("keys"))]),
        what = "The on-screen button icons, chosen once at start.",
        cost = "-",
        rec = "Auto, or the pad you play with.",
        src = "crates/larp-hle/src/settings/extra.rs, apps/larp/src/run.rs menu_choices"),
    // ---------------------------------------------------------------- picture & world
    o!("LARP_VIGNETTE", Picture, "Vignette",
        Kind::Choice(&[("F10 / off", None), ("Off", Some("off")), ("On", Some("on"))]),
        what = "The darker screen edges of the final picture.",
        cost = "-",
        rec = "Off.",
        src = "crates/larp-game/src/settings.rs (vignette), larp-shader by_hash/no_vignette.rs"),
    o!("LARP_FILM_GRAIN", Picture, "Film grain",
        Kind::Choice(&[("F10 / cutscenes", None), ("Off", Some("off")), ("Cutscenes only", Some("cutscenes only")), ("On", Some("on"))]),
        what = "The game's film grain.",
        cost = "-",
        rec = "Cutscenes only (default).",
        src = "crates/larp-game/src/settings.rs (film_grain)"),
    o!("LARP_WEATHER_FIX", Picture, "Weather schedule fix",
        Kind::Choice(&[("F10 / on", None), ("On", Some("1")), ("Off", Some("0"))]),
        what = "Lets weather a mission forced go back to the game's own schedule.",
        cost = "-",
        rec = "On (default).",
        src = "apps/larp/src/weather.rs, run.rs"),
    o!("LARP_WEATHER_SEASON_SYNC", Picture, "Season sync",
        Kind::Choice(&[("F10 / on", None), ("On", Some("1")), ("Off", Some("0"))]),
        what = "Moves a save's season forward to the story's (never back).",
        cost = "-",
        rec = "On (default).",
        src = "apps/larp/src/weather.rs, run.rs"),
    // ---------------------------------------------------------------- memory & quality
    Opt {
        sink: Sink::Arg,
        ..o!("--console", Memory, "Console profile",
            Kind::Choice(&[("F10 / Series X", None), ("Series X", Some("series-x")), ("Series S (less VRAM)", Some("series-s"))]),
            what = "The console the game sees: Series S asks for less memory and detail.",
            cost = "Series S looks softer.",
            rec = "Series X on 12 GB+; Series S on 8-10 GB cards.",
            src = "apps/larp/src/main.rs Run --console")
    },
    Opt {
        sink: Sink::Arg,
        ..o!("--stream-budget", Memory, "Streaming budget",
            Kind::Number { min: 1000.0, max: 8000.0, step: 250.0, decimals: 0, unit: "MB", unset: "Console" },
            what = "Caps memory for streamed textures and geometry; the game drops levels to fit.",
            cost = "Lower = blurrier far textures.",
            rec = "Unset on 16 GB cards; 3000 on 12 GB; 2500 on 8 GB.",
            src = "apps/larp/src/main.rs Run --stream-budget")
    },
    Opt {
        sink: Sink::Arg,
        ..o!("--card-budget", Memory, "Card memory budget",
            Kind::Number { min: 2000.0, max: 32000.0, step: 500.0, decimals: 0, unit: "MB", unset: "System" },
            what = "The VRAM budget larp goes by, where lower than the system's.",
            cost = "-",
            rec = "Unset; set it if other programs share the card.",
            src = "apps/larp/src/main.rs Run --card-budget")
    },
    o!("LARP_TEXTURE_DETAIL", Memory, "Texture detail",
        Kind::Choice(&[("F10 / full", None), ("Full", Some("full")), ("1 level down", Some("1 level down")), ("2 levels down", Some("2 levels down"))]),
        what = "Streamed textures one or two levels coarser at every distance.",
        cost = "Softer textures; saves a large share of texture VRAM.",
        rec = "Full on 12 GB+; 1 level down on 8 GB.",
        src = "crates/larp-game/src/settings.rs (texture_detail)"),
    o!("LARP_KEPT_MIPS_MB", Memory, "Unused-mip cache",
        Kind::Number { min: 0.0, max: 512.0, step: 32.0, decimals: 0, unit: "MB", unset: "Auto" },
        what = "Ceiling for unused texture levels kept for revisits; 0 turns the cache off.",
        cost = "Smaller = rereads when you return to an area.",
        rec = "Auto; 128 on 8 GB cards.",
        src = "crates/larp-gpu/src/mips.rs"),
    // The four memory fixes are on in the code (unset = on, =0 = off). Figures: one play
    // run each with all four on vs all off (different routes, 5 and 7 min), not an A/B.
    o!("LARP_MEM_PIPELINES", Memory, "Let go of unused pipeline variants",
        Kind::Switch { on: None, off: Some("0") },
        what = "Keeps only the quad-mask pipeline variants a draw used in an earlier run. The guessed ones (quad prewarm) are still compiled into the driver's cache, then let go.",
        cost = "A variant drawn for the first time is rebuilt from the driver cache; until then that effect draws with its base pipeline, so a fade-in can flicker (dithered) for a few frames.",
        rec = "On (default). Measured: about 3.8 GB less driver memory and 1 GB less VRAM before world entry (19,382 -> 3,526 resident pipelines).",
        src = "crates/larp-gpu/src/pipeline/make.rs release_undrawn_quads"),
    o!("LARP_MEM_WC_TOUCH", Memory, "Write-combined heap on first touch",
        Kind::Switch { on: None, off: Some("0") },
        what = "Commits the game's write-combined heap 2 MB at a time when a page is first used, not when it is handed out.",
        cost = "One page fault per 2 MB on first write, mostly while loading.",
        rec = "On (default). Measured: about 1.1 GB less commit.",
        src = "crates/larp-gpu/src/wcdemand.rs reserved"),
    o!("LARP_MEM_XMEM_TOUCH", Memory, "Big game heaps on first touch",
        Kind::Switch { on: None, off: Some("0") },
        what = "The game's big heaps (64 MB and more) are reserved and committed 2 MB at a time when first used.",
        cost = "As above. A Windows call that reads an untouched part directly would fail (not seen); turn this one off alone if something breaks.",
        rec = "On (default). Measured: about 0.86 GB less commit.",
        src = "crates/larp-gpu/src/wcdemand.rs xmem_touch, crates/larp-hle/src/modules/xmem.rs"),
    o!("LARP_MEM_HEAPS", Memory, "Smaller buffer heaps",
        Kind::Switch { on: None, off: Some("0") },
        what = "Placed-buffer heaps of 64 MB instead of 128 MB, so less of them sits empty.",
        cost = "More, smaller heaps; no cost seen.",
        rec = "On (default). Measured: about 0.45 GB less VRAM and 0.19 GB less RAM.",
        src = "crates/larp-gpu/src/heaps.rs heap_size"),
    o!("LARP_MEM_MI_PURGE", Memory, "Fast allocator purge",
        ON1,
        what = "The memory allocator gives freed memory back to Windows after 100 ms instead of 1 s.",
        cost = "More decommit/recommit calls on busy threads; may add hitches.",
        rec = "Off (default). No measurable saving (0.1-0.3 GB, within run noise).",
        src = "apps/larp/src/main.rs purge_delay_ms"),
    // ---------------------------------------------------------------- advanced
    o!("LARP_LOG", Advanced, "Log level",
        Kind::Choice(&[
            ("Default", None),
            ("Errors", Some("error")),
            ("Warnings", Some("warn")),
            ("Info", Some("info")),
            ("Info + remaps", Some("info,larp_gpu::remaps=info")),
        ]),
        what = "How much goes to play.log (release builds stop at info).",
        cost = "-",
        rec = "Info (our play value).",
        src = "crates/larp-core/src/logging.rs"),
    o!("LARP_PERF_OVERLAY", Advanced, "Performance overlay",
        Kind::Choice(&[("F10 / off", None), ("Off", Some("0")), ("Small", Some("mini")), ("Medium", Some("1"))]),
        what = "The frame-time panel from the start; F9 toggles it in game.",
        cost = "A little CPU.",
        rec = "Off for play (F9 still toggles it).",
        src = "crates/larp-gpu/src/overlay/perf.rs"),
    o!("LARP_NO_MODS", Advanced, "Load mods",
        Kind::Switch { on: None, off: Some("1") },
        what = "Loads .dll/.asi files from the mods folder.",
        cost = "Mods can hurt stability.",
        rec = "Off unless you use mods.",
        src = "apps/larp/src/mods.rs"),
    o!("LARP_UNTOLD_ALL", Advanced, "Refill all untold textures",
        ON1,
        what = "Fallback: refills every untold texture each frame, not only those a draw reads (our change).",
        cost = "More copy bandwidth per frame.",
        rec = "Off; on only if a video or screen freezes.",
        src = "crates/larp-gpu/src/texevents.rs untold_all"),
    o!("LARP_DIAG_SCREENS", Advanced, "Screen diagnostics",
        ON1,
        what = "Extra log lines for the screen hunts (stand-ins, drops, memory tags).",
        cost = "Log volume and some CPU.",
        rec = "Off.",
        src = "crates/larp-gpu/src/diag.rs screens"),
    // ---------------------------------------------------------------- folders (machine)
    o!("LARP_DLSS_PATH", Advanced, "DLSS / Streamline folder",
        Kind::Path { folder: true },
        what = "Where NGX finds DLSS models; also searched for Streamline.",
        cost = "-",
        rec = "Empty = bin\\dlss beside larp.exe.",
        src = "crates/larp-gpu/src/dlssfg.rs, slfg.rs",
        machine = true),
    o!("LARP_DATA_DIR", Advanced, "Saves & settings folder",
        Kind::Path { folder: true },
        what = "Where the game's saves and settings live (LARP_DATA_DIR).",
        cost = "-",
        rec = "Empty = data\\ in the Larp folder.",
        src = "crates/larp-core/src/config.rs",
        machine = true),
    o!("LARP_CACHE_DIR", Advanced, "Cache folder",
        Kind::Path { folder: true },
        what = "Translated shaders and compiled pipelines (LARP_CACHE_DIR). Safe to delete; rebuilt on the next start.",
        cost = "-",
        rec = "Empty = cache\\ in the Larp folder.",
        src = "crates/larp-core/src/config.rs",
        machine = true),
    o!("LARP_SHADER_REPLACE", Advanced, "Shader replacement folder",
        Kind::Path { folder: true },
        what = "Folder of replacement shaders.",
        cost = "-",
        rec = "Empty = bin\\shader-replace.",
        src = "crates/larp-gpu/src/shader_replace.rs",
        machine = true),
];

pub fn find(id: &str) -> Option<&'static Opt> {
    OPTIONS.iter().find(|o| o.id == id)
}

/// Whether `value` is one the option can hold.
pub fn valid(o: &Opt, value: &str) -> bool {
    match o.kind {
        Kind::Switch { on, off } => on == Some(value) || off == Some(value),
        Kind::Choice(list) => list.iter().any(|(_, v)| *v == Some(value)),
        Kind::Number { min, max, .. } => value.parse::<f64>().is_ok_and(|n| n >= min - 1e-9 && n <= max + 1e-9),
        Kind::Path { .. } => !value.trim().is_empty(),
    }
}

pub fn format_number(n: f64, decimals: usize) -> String {
    format!("{n:.decimals$}")
}

// ------------------------------------------------------------------------------- presets

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Morphberry,
    Balanced,
    LowEnd,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Morphberry, Preset::Balanced, Preset::LowEnd];

    pub fn key(self) -> &'static str {
        match self {
            Preset::Morphberry => "morphberry",
            Preset::Balanced => "balanced",
            Preset::LowEnd => "low-end",
        }
    }

    pub fn from_key(key: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Preset::Morphberry => "Morphberry",
            Preset::Balanced => "Balanced",
            Preset::LowEnd => "Low-end / 8 GB",
        }
    }

    pub fn tagline(self) -> &'static str {
        match self {
            Preset::Morphberry => "Recommended · RTX 40/50, 16 GB+ VRAM",
            Preset::Balanced => "RTX 30/40, RX 6000/7000 · 10-12 GB VRAM",
            Preset::LowEnd => "8 GB cards, 16 GB RAM, laptops",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Preset::Morphberry => "Our own play setup, exactly: 4K DLSS Quality, DLSS-G 2x over Streamline, HDR, DLSS 5 NR and every stutter fix on, no diagnostics.",
            Preset::Balanced => "All stutter fixes, balanced render scale, frame generation 2x on any generator, no NR, a 3 GB streaming budget.",
            Preset::LowEnd => "Series S profile, 1080p output, Performance scale, coarser textures, no prewarm or NR, smaller caches.",
        }
    }

    /// The preset's values (options not named here are not set).
    pub fn values(self) -> Values {
        let pairs: &[(&str, &str)] = match self {
            // The setup we play with, exactly: its env and its `run ... --console series-x
            // --execute`, less the folders (per machine: LARP_DATA_DIR, LARP_CACHE_DIR,
            // LARP_DLSS_PATH, LARP_SHADER_REPLACE, LARP_DLSS_NR_PATH). The LARP_MEM_* fixes are
            // not named: they are on in the code (unset), here and in every preset.
            Preset::Morphberry => &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_RESOLUTION", "3840x2160"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "0.667"),
                ("LARP_FRAME_RATE", "1000"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_FRAME_GENERATOR", "dlss"),
                ("LARP_FG_BACKEND", "streamline"),
                ("LARP_REFLEX", "on"),
                ("LARP_HDR", "1"),
                ("LARP_DLSS_NR", "1"),
                ("LARP_PIPELINE_WAIT_MS", "8"),
                ("LARP_PIPELINE_DROP_GRACE_MS", "1500"),
                ("LARP_PSO_PRECOMPILE", "1"),
                ("LARP_KEEP_WORLD_LOAD", "1"),
                ("LARP_QUAD_PREWARM", "1"),
                ("LARP_NO_MODS", "1"),
                ("LARP_LOG", "info"),
                ("LARP_PROMPTS", "xbox"),
                ("--console", "series-x"),
            ],
            Preset::Balanced => &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_UPSCALER_SCALE", "0.58"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_REFLEX", "on"),
                ("LARP_DLSS_NR", "0"),
                ("LARP_PIPELINE_WAIT_MS", "8"),
                ("LARP_PIPELINE_DROP_GRACE_MS", "1500"),
                ("LARP_PSO_PRECOMPILE", "auto"),
                ("LARP_KEEP_WORLD_LOAD", "1"),
                ("LARP_NO_MODS", "1"),
                ("LARP_LOG", "info"),
                ("--console", "series-x"),
                ("--stream-budget", "3000"),
            ],
            Preset::LowEnd => &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_UPSCALER_SCALE", "0.5"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_REFLEX", "on"),
                ("LARP_DLSS_NR", "0"),
                ("LARP_PIPELINE_WAIT_MS", "8"),
                ("LARP_PIPELINE_DROP_GRACE_MS", "1500"),
                ("LARP_PSO_PRECOMPILE", "auto"),
                ("LARP_KEEP_DRAWN_PIPELINES", "0"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_KEPT_MIPS_MB", "128"),
                ("LARP_NO_MODS", "1"),
                ("LARP_LOG", "info"),
                ("--console", "series-s"),
                ("--stream-budget", "2500"),
            ],
        };
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
}

/// The non-machine part of `values` (what presets and profiles compare and hold).
pub fn tunables(values: &Values) -> Values {
    values
        .iter()
        .filter(|(k, _)| find(k).is_some_and(|o| !o.machine))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Puts the preset's values in place of every non-machine value; folders are kept.
pub fn apply_preset(values: &mut Values, preset: Preset) {
    values.retain(|k, _| find(k).is_some_and(|o| o.machine));
    values.extend(preset.values());
}

/// The preset `values` equals (machine options aside), if any.
pub fn matching_preset(values: &Values) -> Option<Preset> {
    let mine = tunables(values);
    Preset::ALL.into_iter().find(|p| p.values() == mine)
}

// ------------------------------------------------------------------------------- hardware

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vendor_id: Option<u32>,
    /// Dedicated video memory in bytes; `None` where unknown or unified.
    pub vram: Option<u64>,
    pub ram: Option<u64>,
}

pub const GIB: u64 = 1 << 30;

/// The preset that suits the hardware.
pub fn suggest(hw: &Hardware) -> Preset {
    let ram_gb = hw.ram.map(|r| (r + GIB / 2) / GIB);
    let vram_gb = hw.vram.map(|v| (v + GIB / 2) / GIB);
    let nvidia = hw.vendor_id == Some(0x10de);
    let name = hw.gpu.as_deref().unwrap_or("").to_ascii_uppercase();
    let rtx_40_50 = nvidia && ["RTX 40", "RTX 50", "RTX 4", "RTX 5"].iter().any(|s| name.contains(s));
    if ram_gb.is_some_and(|r| r < 24) || vram_gb.is_some_and(|v| v < 10) {
        return Preset::LowEnd;
    }
    match vram_gb {
        Some(v) if v >= 15 && rtx_40_50 => Preset::Morphberry,
        Some(_) => Preset::Balanced,
        None => Preset::Balanced,
    }
}

// ------------------------------------------------------------------------------- launch

/// The environment changes for the child: every inherited `LARP_*` is removed (as the
/// upstream `launch.ps1` clears them), then these are set.
pub fn env_for(values: &Values, base: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = base.to_vec();
    for o in OPTIONS.iter().filter(|o| o.sink == Sink::Env) {
        let Some(v) = values.get(o.id) else { continue };
        if !valid(o, v) {
            continue;
        }
        if let Some(need) = o.needs
            && !values.get(need).is_some_and(|nv| find(need).is_some_and(|n| valid(n, nv)))
        {
            continue;
        }
        out.retain(|(k, _)| k != o.id);
        out.push((o.id.to_string(), v.clone()));
    }
    out
}

/// The arguments of `larp.exe`: `run <game exe> [--console ..] [--stream-budget ..]
/// [--card-budget ..] --execute`.
pub fn args_for(values: &Values, game_exe: &str) -> Vec<String> {
    let mut args = vec!["run".to_string(), game_exe.to_string()];
    for o in OPTIONS.iter().filter(|o| o.sink == Sink::Arg) {
        if let Some(v) = values.get(o.id).filter(|v| valid(o, v)) {
            args.push(o.id.to_string());
            args.push(v.clone());
        }
    }
    args.push("--execute".to_string());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> Values {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn morphberry_is_our_play_setup() {
        // The play script's env, folders aside.
        let env = env_for(&Preset::Morphberry.values(), &[]);
        let got: Values = env.into_iter().collect();
        let want = map(&[
            ("LARP_DISPLAY_MODE", "borderless"),
            ("LARP_RESOLUTION", "3840x2160"),
            ("LARP_UPSCALER", "dlss"),
            ("LARP_UPSCALER_SCALE", "0.667"),
            ("LARP_FRAME_RATE", "1000"),
            ("LARP_FRAME_GENERATION", "2x"),
            ("LARP_FRAME_GENERATOR", "dlss"),
            ("LARP_FG_BACKEND", "streamline"),
            ("LARP_REFLEX", "on"),
            ("LARP_HDR", "1"),
            ("LARP_DLSS_NR", "1"),
            ("LARP_PIPELINE_WAIT_MS", "8"),
            ("LARP_PIPELINE_DROP_GRACE_MS", "1500"),
            ("LARP_PSO_PRECOMPILE", "1"),
            ("LARP_KEEP_WORLD_LOAD", "1"),
            ("LARP_QUAD_PREWARM", "1"),
            ("LARP_NO_MODS", "1"),
            ("LARP_LOG", "info"),
            ("LARP_PROMPTS", "xbox"),
        ]);
        assert_eq!(got, want);
        assert!(!got.contains_key("LARP_PERF_OVERLAY"), "no diagnostics in play");
        assert_eq!(
            args_for(&Preset::Morphberry.values(), r"D:\Games\Title\game_scarlett_master.exe"),
            ["run", r"D:\Games\Title\game_scarlett_master.exe", "--console", "series-x", "--execute"]
        );
    }

    #[test]
    fn every_preset_value_is_a_known_valid_non_machine_option() {
        for p in Preset::ALL {
            for (k, v) in p.values() {
                let o = find(&k).unwrap_or_else(|| panic!("{p:?}: unknown option {k}"));
                assert!(valid(o, &v), "{p:?}: {k}={v} is not a value of the option");
                assert!(!o.machine, "{p:?}: {k} is per machine");
            }
        }
    }

    #[test]
    fn option_ids_are_unique_and_documented() {
        let mut seen = std::collections::BTreeSet::new();
        for o in OPTIONS {
            assert!(seen.insert(o.id), "duplicate {}", o.id);
            assert!(!o.what.is_empty() && !o.rec.is_empty() && !o.src.is_empty(), "{} lacks a tooltip", o.id);
            assert_eq!(o.sink == Sink::Arg, o.id.starts_with("--"), "{}", o.id);
            if let Some(n) = o.needs {
                assert!(find(n).is_some(), "{} needs unknown {n}", o.id);
            }
        }
    }

    #[test]
    fn low_end_cuts_memory_and_drops_the_heavy_extras() {
        let v = Preset::LowEnd.values();
        for gone in ["LARP_QUAD_PREWARM", "LARP_KEEP_WORLD_LOAD"] {
            assert!(!v.contains_key(gone), "{gone} set in low-end");
        }
        assert_eq!(v["LARP_DLSS_NR"], "0");
        assert_eq!(v["LARP_KEEP_DRAWN_PIPELINES"], "0");
        assert_eq!(v["--console"], "series-s");
        let scale: f64 = v["LARP_UPSCALER_SCALE"].parse().unwrap();
        let ours: f64 = Preset::Morphberry.values()["LARP_UPSCALER_SCALE"].parse().unwrap();
        assert!(scale < ours);
        let args = args_for(&v, "g.exe");
        assert_eq!(args, ["run", "g.exe", "--console", "series-s", "--stream-budget", "2500", "--execute"]);
    }

    #[test]
    fn the_memory_fixes_are_code_defaults_in_every_preset() {
        for id in ["LARP_MEM_PIPELINES", "LARP_MEM_WC_TOUCH", "LARP_MEM_XMEM_TOUCH", "LARP_MEM_HEAPS"] {
            let o = find(id).unwrap();
            assert_eq!(o.group, Group::Memory, "{id}");
            let Kind::Switch { on, off } = o.kind else { panic!("{id}") };
            assert_eq!((on, off), (None, Some("0")), "{id}: on is the default, off writes 0");
        }
        let Kind::Switch { on, off } = find("LARP_MEM_MI_PURGE").unwrap().kind else { panic!() };
        assert_eq!((on, off), (Some("1"), None), "MI_PURGE: off unless asked");
        for p in Preset::ALL {
            let v = p.values();
            assert!(!v.keys().any(|k| k.starts_with("LARP_MEM_")), "{p:?} sets a LARP_MEM_ switch");
            assert!(!env_for(&v, &[]).iter().any(|(k, _)| k.starts_with("LARP_MEM_")), "{p:?}");
        }
        let off = map(&[("LARP_MEM_HEAPS", "0"), ("LARP_MEM_MI_PURGE", "1")]);
        assert_eq!(
            env_for(&off, &[]),
            [("LARP_MEM_HEAPS".to_string(), "0".to_string()), ("LARP_MEM_MI_PURGE".to_string(), "1".to_string())]
        );
    }

    #[test]
    fn unset_and_invalid_values_are_not_written() {
        let v = map(&[("LARP_HDR", "maybe"), ("LARP_PIPELINE_WAIT_MS", "99"), ("LARP_REFLEX", "on")]);
        let env = env_for(&v, &[]);
        assert_eq!(env, [("LARP_REFLEX".to_string(), "on".to_string())]);
    }

    #[test]
    fn grace_needs_the_wait_budget() {
        let only_grace = map(&[("LARP_PIPELINE_DROP_GRACE_MS", "1500")]);
        assert!(env_for(&only_grace, &[]).is_empty());
        let both = map(&[("LARP_PIPELINE_DROP_GRACE_MS", "1500"), ("LARP_PIPELINE_WAIT_MS", "8")]);
        assert_eq!(env_for(&both, &[]).len(), 2);
        let hdr_less = map(&[("LARP_HDR_PAPER_WHITE", "200")]);
        assert!(env_for(&hdr_less, &[]).is_empty());
    }

    #[test]
    fn inverted_switches_write_their_off_value() {
        let o = find("LARP_NO_MODS").unwrap();
        let Kind::Switch { on, off } = o.kind else { panic!() };
        assert_eq!((on, off), (None, Some("1")), "mods on = unset, off = LARP_NO_MODS=1");
        for id in ["LARP_PSO_PRIME", "LARP_KEEP_DRAWN_PIPELINES"] {
            let Kind::Switch { on, off } = find(id).unwrap().kind else { panic!() };
            assert_eq!((on, off), (None, Some("0")), "{id}: on is the default");
        }
    }

    #[test]
    fn values_override_the_base_env_and_base_is_kept() {
        let base = vec![
            ("LARP_CACHE_DIR".to_string(), r"C:\Larp\cache".to_string()),
            ("LARP_DLSS_PATH".to_string(), r"C:\Larp\bin\dlss".to_string()),
        ];
        let v = map(&[("LARP_DLSS_PATH", r"E:\sl")]);
        let env = env_for(&v, &base);
        assert_eq!(
            env,
            [
                ("LARP_CACHE_DIR".to_string(), r"C:\Larp\cache".to_string()),
                ("LARP_DLSS_PATH".to_string(), r"E:\sl".to_string()),
            ]
        );
    }

    #[test]
    fn presets_match_back_and_folders_do_not_count() {
        for p in Preset::ALL {
            let mut v = map(&[("LARP_DLSS_PATH", r"E:\sl")]);
            apply_preset(&mut v, p);
            assert_eq!(v["LARP_DLSS_PATH"], r"E:\sl", "folders survive a preset");
            assert_eq!(matching_preset(&v), Some(p));
            v.insert("LARP_SKIP_INTRO".into(), "1".into());
            assert_eq!(matching_preset(&v), None, "an edit makes it custom");
        }
    }

    #[test]
    fn suggestion_follows_vram_ram_and_card() {
        let hw = |name: &str, vendor: u32, vram: u64, ram: u64| Hardware {
            gpu: Some(name.into()),
            vendor_id: Some(vendor),
            vram: Some(vram * GIB),
            ram: Some(ram * GIB),
        };
        assert_eq!(suggest(&hw("NVIDIA GeForce RTX 5090", 0x10de, 32, 64)), Preset::Morphberry);
        assert_eq!(suggest(&hw("NVIDIA GeForce RTX 4080", 0x10de, 16, 32)), Preset::Morphberry);
        assert_eq!(suggest(&hw("NVIDIA GeForce RTX 4070", 0x10de, 12, 32)), Preset::Balanced);
        assert_eq!(suggest(&hw("AMD Radeon RX 7900 XTX", 0x1002, 24, 32)), Preset::Balanced);
        assert_eq!(suggest(&hw("NVIDIA GeForce RTX 4060", 0x10de, 8, 32)), Preset::LowEnd);
        assert_eq!(suggest(&hw("NVIDIA GeForce RTX 5090", 0x10de, 32, 16)), Preset::LowEnd);
        assert_eq!(suggest(&Hardware::default()), Preset::Balanced);
    }

    #[test]
    fn numbers_format_as_larp_parses_them() {
        assert_eq!(format_number(8.0, 0), "8");
        assert_eq!(format_number(0.25, 2), "0.25");
        let o = find("LARP_PIPELINE_WAIT_MS").unwrap();
        assert!(valid(o, "8") && !valid(o, "0") && !valid(o, "x"));
    }
}
