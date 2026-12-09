# LarpCity (`larp`)

[![CI](https://github.com/larpcity/larp/actions/workflows/ci.yml/badge.svg)](https://github.com/larpcity/larp/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/larpcity/larp?label=latest%20stable)](https://github.com/larpcity/larp/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

## This fork (Morphberry)

This is Morphberry's fork of LarpCity. It is based on upstream **v1.3.0** (`f2d29fe`). On top of that it carries our own fixes for stutter, memory use, textures and screens, a Windows launcher, and several upstream PRs that are still open. Everything below this section is upstream's README; the only change there is two lines that point to the DLSS 5 Neural Rendering guide. Setup, controls and troubleshooting work as described there.

Every fix below says what it changes compared with upstream, why we made it, and how to turn it on or off. The numbers come from our own hand-driven play runs at 4K output. Where a fix hasn't been measured on its own yet, it says so.

**Note on picture quality:** our test builds also load the replacement shaders from **PR #521 by ZerefDragnee1l** (water and shadow fixes). They are not in upstream main, not in this fork's source and not our work, so don't credit clean water or shadows in our screenshots or runs to the fixes below. See [the last part of this section](#shader-fixes-from-pr-521-not-in-this-fork).

### What's new in this push
- **F10 World controls** (fix 15): set the weather (153 of the game's own types, by name), move the time of day forward, freeze the clock, and quit to desktop, from the F10 menu or a pad. Free roam only.
- **Rebased onto upstream v1.3.0.** Our copies of #2586 and #3251 are dropped (both are upstream now). The vignette/grain switch no longer uses frozen copies of the translator sources, so CI's `sources` test passes. The first start after updating translates all shaders again once (upstream's key format changed).
- **Four upstream fixes not in v1.3.0**, cherry-picked unchanged: #4434 and #432 (merged to upstream main after v1.3.0 was cut) and the open #3531 and #3832. See the PR table below. **#432, #3531 and #3832 change shader translation, so the first start after updating translates the affected shaders again.**
- **Five memory fixes** (`LARP_MEM_*`, fix 12). Four are on by default.
- **Screen and texture fixes** (fix 8, extended) for TV, phone and SMS screens that went grey or white, and upstream PR #2259 for black tiles in phone-camera photos (fix 13).
- **The launcher** (`apps/larp-launcher`), described below.
- **Diagnostics** for these hunts, all off by default (fix 14).

### Measured: memory before and after the memory fixes
Two play runs of our build, one with all five `LARP_MEM_*` fixes off and one with all five on. One run each, on different routes (7.4 and 5.1 min after world entry):

| | fixes off | fixes on |
|---|---|---|
| Peak process private memory | 35.6 GB | **28.1 GB** |
| Peak system commit | 52.0 GB | **44.5 GB** |
| Page file grew by | 8.1 GB | **0 (the commit limit stayed 44.9 GB)** |
| Peak video memory | 16.7 GB | **15.1 GB** |
| Least free RAM | 3.4 GB | 6.1 GB |
| Process private 60 s / 300 s after world entry | 33.9 / 34.8 GB | 26.9 / 28.1 GB |

At every matched time the fixed run used about 7 GB less private memory and commit. Commit still rose slowly during play, so a long session can still reach the limit and grow the page file; the fixes move that point later.

**Frames in the fixed run** (4K output, DLSS Quality, DLSS frame generation 2x, Reflex, HDR, NR on), from 60 s after world entry to the end (4.1 min):
- 34.9 rendered fps on average (69.5 shown with frame generation), 28.7 ms average frame time;
- 1% low 21.6 fps, 0.1% low 16.0 fps;
- lowest and highest one-second average 28 and 43 rendered fps;
- worst frame 86 ms, no frame over 100 ms.

Counting from 15 s after world entry instead, the 1% / 0.1% lows are 17.2 / 6.2 fps: two freezes of 532 ms (the end of the intro cutscene) and 489 ms came in the first minute. We could not attribute them; the run without the fixes didn't have them, on a different route. That run also had `LARP_MEM_MI_PURGE=1` (now off by default) and the `LARP_DIAG_MEM` diagnostic on.

### A/B recipe for testers
The four default-on fixes only change what is committed and when, so they can be compared on the same exe and the same cache (switching them doesn't re-warm anything).
1. Use one exe, one save, and the same route each time (for example: load the save, drive the same loop for 5 minutes).
2. **Side A (fixes off, upstream behaviour):** set `LARP_MEM_PIPELINES=0`, `LARP_MEM_WC_TOUCH=0`, `LARP_MEM_XMEM_TOUCH=0`, `LARP_MEM_HEAPS=0`.
3. **Side B (default):** leave all four unset.
4. Alternate A, B, A, B (at least two runs each). Don't clear any cache between runs.
5. Record for each run:
   - peak **Commit size** of `larp.exe` (Task Manager → Details, add the column) and the system **Committed** figure with its limit (Task Manager → Performance → Memory). A limit that rises during play means the page file grew.
   - peak dedicated GPU memory;
   - frame times with PresentMon or CapFrameX: average fps, 1% and 0.1% lows, frames over 50 ms and over 100 ms.
6. Check the log: with side B it has one line per fix (`pipelines (LARP_MEM_PIPELINES)`, `write-combined heap (LARP_MEM_WC_TOUCH)`, `xmem (LARP_MEM_XMEM_TOUCH)`, `placed buffers (LARP_MEM_HEAPS)`).
7. To find which fix does what, set one of them to `0` at a time.
8. With `LARP_MEM_PIPELINES` on, watch for a few frames of dithered fade-in flicker the first time an effect appears (see fix 12a).

### Our fixes

#### 1. Pipeline drop grace
- **Problem:** with a per-frame wait budget, a draw whose pipeline isn't ready is skipped once. The next time it's asked for, it waits in full, which can freeze a frame for hundreds of ms.
- **How it works:** a colour-writing pipeline that is asked for every frame may be skipped again for a short window after its first skip, instead of waiting in full. One-off draws are still skipped only once.
- **Why:** in A/B runs on an earlier build (same exe, hand-driven), pipeline freezes in play went from 4 to 0, and hitches over 100 ms went from 5.0 to 1.9 per minute.
- **Flag:** `LARP_PIPELINE_DROP_GRACE_MS=<ms>`. Default `0` (off, a single skip as upstream). We play with `1500`. Opt-in.
- **Needs:** `LARP_PIPELINE_WAIT_MS` (upstream, default `0` = off). We play with `8`. Without a wait budget there is nothing to skip. The grace continues our closed PR #942.

#### 2. Driver precompile (our closed upstream PR #966)
- **Problem:** on NVIDIA, a pipeline made from its cached blob is rebuilt from scratch (0.3–3 s for large ones) when the driver's own shader cache doesn't have it, for example after a driver update or a cleared cache. In one run, a single such pipeline took 991 ms at its first draw.
- **How it works:** at the start-up hold (the shader counter at the menu), every listed pipeline is made once. This fills the driver's cache, so play doesn't pay for it.
- **Why:** A/B starting from an empty NVIDIA cache:
  - pipeline waits in play went from 1 to 0;
  - hitches of 50–100 ms went from 21.0 to 16.0 per minute;
  - the worst frame went from 329 to 225 ms;
  - hitches over 100 ms didn't change (0.5 vs 0.6 per minute);
  - the cost was a menu hold about 25 s longer.
- **Flag:** `LARP_PSO_PRECOMPILE`:
  - `1`: every start;
  - `auto`: once per adapter and driver, on a discrete NVIDIA card;
  - unset or anything else: off.

  Default off. We play with `1`. Opt-in.

#### 3. Pipeline priming
- **Problem:** NVIDIA's driver does a pipeline's one-time work the first time the pipeline is bound, which can land inside a frame.
- **How it works:** each new pipeline is bound once on a throwaway command list right after it's made, on the thread that made it. That list never reaches the GPU.
- **Why:** in a bench on the card, a pipeline's first bind cost 35–55 µs for a small one (far more for the game's) and 0.1–0.2 µs once primed. **Not yet measured in play on its own.**
- **Flag:** `LARP_PSO_PRIME`. Default on; `0` turns it off. We play with the default (on).

#### 4. Keep world-load pipelines (our PR #967, in upstream)
- Pipelines the game creates while a world loads are kept once made, instead of being made again at their first draws. `LARP_KEEP_WORLD_LOAD=1`. Default off. We play with `1`.

#### 5. Quad-mask variant prewarm (our PR #970, in upstream)
- The dithered fade-in variant is queued at start-up for every pipeline that can take it, instead of compiling at its first fade-in (0.3–1.8 s each). `LARP_QUAD_PREWARM=1`. Default off. We play with `1`. With fix 12a the guessed variants are compiled into the driver's cache and then let go, so they no longer stay in memory.

#### 6. Reused read buffers (memory churn)
- **Problem:** every streamed read had its own freshly allocated buffer, freed afterwards. In the first 30 s in a new area that came to 1 GB of texture-read buffers (1,127 allocator commits) and 1.5 GB of DirectStorage buffers (924 commits), each one committed, zeroed and decommitted again.
- **How it works:** read buffers are kept for the next reads instead: up to 64 MiB for texture reads, and one buffer of up to 4 MiB per use per DirectStorage worker. Larger ones are freed as before. Upstream's #3951 (one file handle per DirectStorage worker) and this fix work side by side.
- **Why:** less allocator work while an area streams in. **The effect on frame times is not yet measured on its own.**
- **Flag:** none. Always on.

#### 7. ReadFile read beside
- **Problem:** a synchronous `ReadFile` read straight into game memory and held that memory for the whole disk read. Any change to the game's memory mapping that touched the buffer waited for the drive, with the mapping table held.
- **How it works:** synchronous reads go into a buffer of the reading thread first and are then copied in. Game memory is never held during the disk read. The game sees exactly what the kernel would return.
- **Why:** **not yet measured on its own.** The `larp_gpu::remaps` log line reports the ms per frame that mapping changes spend waiting for reads.
- **Flag:** none. Always on.

#### 8. Texture and screen fixes
- **Problem:** characters sometimes washed out (shirts grey, faces white for a moment) while their texture layers loaded. TV, phone and SMS screens turned grey or white, sometimes for a whole video.
- **How it works:**
  - A texture slot still waiting for its texture samples #1818's stand-in. Here it has **alpha 0** and is read through an **sRGB view** when the game's view is sRGB, so a missing decal, makeup or tint layer adds nothing.
  - A view of nothing (no object, or address 0) reads zeros, as on the console, not the grey stand-in.
  - Loaded textures of **256 KiB or less** are detiled immediately instead of through #3045's deferred detile thread.
  - A slot written before its texture's entry exists, or while the texture is still being created, is made again once the entry arrives (an early wake), and that texture moves to the front of the detile queue.
  - A slot that has shown real content keeps its last texture: while the next one arrives, when the game drops the slot's record and places it again, and when the view's object ends. It never falls back to the stand-in.
  - A texture the game fills itself without telling us (video frames, phone screens) gets its host copy filled at the slot write, and is refilled before a submission only when a draw reads it and its memory changed since (read from the write-watch journal the layer already keeps; no new tracking). `LARP_UNTOLD_ALL=1` refills every such texture once per frame instead, as a fallback if a video or screen freezes.
- **Why:** seen in play. **Not measured as numbers.** Refill traffic for videos was about 209 MB/s in a run that refilled every frame and 35 MB/s in a run with the draw-and-change rule (two runs, not an A/B).
- **Flag:** none, apart from the `LARP_UNTOLD_ALL` fallback (default off).

#### 9. DLSS 5 Neural Rendering (our PR #3157)
- **Flags:**
  - `LARP_DLSS_NR`: `1`/`on`/`true`/`yes` or `0`/`off`/`false`/`no`. Default off. We play with `1`.
  - `LARP_DLSS_NR_PATH=<file or folder>`: where to find a `nvngx_dlssnr.dll` you supply. It is never downloaded, and it is SHA-256 checked before it loads.

  These are the only two NR environment variables; all tuning is in `F10 -> DLSS 5` or `dlss5.ini` (defaults: preset B, natural style, local tone 0.0, mix 0.6). `F11` turns NR on and off; `Ctrl+F11` shows a split-screen comparison. Full details are in [docs/dlss5.md](docs/dlss5.md).
- **Why:** not a speed fix; it changes the look. Upstream v1.3.0's #3838 (Streamline frame generation gets the game's camera) works alongside it.

#### 10. Vignette and film grain switches (F10 -> Picture)
- **Vignette:** `LARP_VIGNETTE` = `0`/`off` or `1`/`on`. **Default off** in this fork (edges left out). Takes effect at the next start.
- **Film grain:** `LARP_FILM_GRAIN` = `0`/`off`, `1`/`cutscenes`, or `2`/`on`. **Default cutscenes only.** Changes immediately.
- Both are changed per shader by hash, so other shaders keep their cached translations. We play with the defaults.

#### 11. Weather fix (by sov87)
- Forced weather is released so the game's own schedule continues (a freeze set by a mod is kept), and a save's season is moved forward to match the story, never back.
- `LARP_WEATHER_FIX` and `LARP_WEATHER_SEASON_SYNC`: default on; `0` turns each off. Also in `F10` (World tab). Game build 1.0.2.1 only. The F10 World controls (fix 15) build on it.
- **Credit:** sov87, [larp-weather-fix](https://github.com/sov87/larp-weather-fix) (GPL-3.0-or-later), as carried by SASKOMANDO/SAS-CNF-LARP-LAUNCHER 1.3 (`870c07e`).

#### 12. Memory fixes (`LARP_MEM_*`)
We found the memory with a site census (fix 14): which code commits the big blocks, and how much of each is ever touched. These five go after memory that was committed but never used. Each decision is made once, when the memory is allocated; nothing is tracked per page or per frame. Measured results are in the table above (one run each, different routes).
- **12a. `LARP_MEM_PIPELINES`: let go of fade-in variants nobody drew.** Default **on**; `0` turns it off.
  - **Problem:** with quad prewarm, 19,382 graphics pipelines stayed resident after the menu hold, most of them (by our count, about 16,400) guessed fade-in variants that were never drawn. Each holds driver memory; the NVIDIA driver grew two 2 GiB blocks for them.
  - **How it works:** the guessed variants are still compiled at the hold, so the driver's cache and our blob have them. Only variants that a draw used in an earlier run stay resident. If a let-go variant is drawn, that frame uses its base pipeline (no wait), the variant is made again from the driver's cache, and it is listed so the next start keeps it.
  - **Measured:** 3,526 resident pipelines instead of 19,382; NVIDIA driver memory about **3.8 GB lower**, and 1.0 GB less video memory before world entry. No pipeline backlog or extra drops in play.
  - **Cost:** the first time a let-go variant is drawn, its effect can show a few frames of dithered fade-in flicker. We didn't see it, but the fallback isn't counted in the log.
- **12b. `LARP_MEM_WC_TOUCH`: write-combined heap on first touch.** Default **on**; `0` turns it off.
  - **Problem:** the game's write-combined heap was committed when each allocation was handed out; 1.13 of its 1.5 GB was never touched (never in the working set).
  - **How it works:** the heap is reserved, and the first touch of a page commits the 2 MiB around it inside that allocation.
  - **Measured:** **1.13 GB** less commit (382 MB instead of 1,515 MB).
  - **Cost:** one page fault per 2 MiB on first write, mostly while loading.
- **12c. `LARP_MEM_XMEM_TOUCH`: the game's big heaps on first touch.** Default **on**; `0` turns it off.
  - **Problem:** the game reserves and commits heaps of 64 MiB and more in one call. One 563 MB heap was never touched at all, and two others only partly.
  - **How it works:** those heaps are only reserved; the first touch commits 2 MiB at a time. The game is still told they are committed. Our own copies through the kernel commit first and retry if they meet an untouched page.
  - **Measured:** **0.86 GB** less commit; the untouched 563 MB heap now holds about 2 MB.
  - **Cost:** as 12b. A Windows call that reads or writes an untouched part of such a heap directly (it can't fault) would fail. We haven't seen one; if something breaks, turn this fix off alone.
- **12d. `LARP_MEM_HEAPS`: smaller buffer heaps.** Default **on**; `0` turns it off.
  - **How it works:** the layer's placed-buffer heaps are 64 MiB instead of 128 MiB, so less of each sits empty. They still hold two of the largest buffers placed in them.
  - **Measured:** about **0.45 GB** less video memory and 0.19 GB less RAM.
- **12e. `LARP_MEM_MI_PURGE`: faster allocator purge.** Default **off**; `1` turns it on (`LARP_MEM_MI_PURGE_MS`, 0–1000, sets the delay; default 100).
  - **How it works:** mimalloc gives freed memory back to Windows after 100 ms instead of 1 s.
  - **Measured:** no clear saving (0.1–0.3 GB, within the difference between routes). It adds decommit and recommit calls on busy threads, so it stays off.
- **What's left:** the biggest owner is the copy of video memory that Windows keeps in system commit. It grows by about 10 GB in the first 35 s after world entry. None of these fixes touches it.

#### 13. Phone-camera photos and large indirect dispatches
- **Photos:** in-game phone-camera photos can come out with black bands or tiles (upstream issue #2330). We carry upstream **PR #2259**: the copy of the photo is now ordered after the passes that write it (a barrier or a copy wait around it). Upstream testers confirmed it on AMD; **not yet confirmed on NVIDIA in our runs.**
- **Indirect split:** an indirect dispatch with a group base was split into at most 2 parts of 65,535 groups; a bigger one ran only its first 65,535 groups, with no log line. It now splits into up to 8 parts (524,280 groups), enough for a full-size 4K or 5K lighting pass. Found while hunting the photo tiles; it was not their cause in the run we checked.
- **Flag:** none. Always on.

#### 14. Diagnostics (off by default)
- `LARP_DIAG_SCREENS=1`: log lines for texture stand-ins, dropped draws, memory tags and copy-backs (targets `larp_gpu::standin`, `larp_gpu::drops`, `larp_gpu::memtags`, `larp_gpu::copyback`). Unset, none of that code runs.
- `LARP_DIAG_MEM=1`: the memory site census. It hooks the process's reserve/commit/map calls at start and logs the biggest sites with how much of each is touched. Unset, nothing is hooked.
- Don't use either for timing runs.

#### 15. F10 World controls: weather, time of day, clock, quit to desktop
- **Open:** `F10`, or **View + Menu** on a pad (also LB + RB + View). LB/RB switch tabs; the **World** tab is second from the left. D-pad or stick moves, A picks, B goes back, X resets a row. With the keyboard: arrows, Enter, Escape, Tab. In the classic panel the same rows are at the bottom of the Picture page.
- **Weather:** a list of the game's own weather types, read from the game's weather data: 153 of its 168 types, by number and name (for example `#36 Rain`, `#52 Sunny (winter)`; the 13 mission looks show as `Mission look 1` … `13`). Picking one sets exactly that type at once and holds it. **Game's schedule** gives the weather back to the game. Left out: the 13 old names the game itself redirects to a newer type, the retired `HAIL` and the art team's `CALIBRATION`.
- **Time of day:** pick an hour and the clock moves forward to it, the way sleeping does: an earlier hour means the next day. It uses the game's own set-clock function (the one its save loader uses), so time keeps running smoothly. The row shows the hour the clock is in (for example "14:00–15:00"), not the minute.
- **Clock:** Running / Frozen. Frozen stops the in-game clock; the game's own scripts (or sleeping) may start it again, and the row always shows the real state.
- **Quit to desktop:** asks first (A quits, B cancels), then closes the game the same way as the window's close button. Progress since your last save is lost. Closing now also waits up to 5 s for a save that is being written, so a save in progress finishes instead of being cut off (this applies to the window's close button too).
- **When it applies:** each control is refused only while something else owns it, and the row says what:
  - **Weather:** a mission is running, a scripted scene's atmosphere preset is active, the weather is still changing over (for example the 45 s change-over after "Game's schedule"), or a script is blending it.
  - **Time of day and Clock:** a mission is running, or a story scene or script has paused the clock (the game's own "clock paused" test). The weather's state never blocks the clock.

  A mission that sets its own weather replaces yours; when it ends, the game's schedule takes over again.
- **What is saved:** a time change is kept in your next save, as after sleeping. The held weather and a frozen clock are not saved: loading a save, or the next start, puts the weather back on the game's schedule and runs the clock. The weather, time and clock rows write nothing to `settings.ini` (the tab's two weather-fix switches are ordinary start settings).
- **Needs:** the weather fix (fix 11, on by default) and game build 1.0.2.1. At start the layer compares the game's code at each address it calls or reads (six functions) with the bytes it expects; if any differ, the controls stay off and the log says so. No new environment variables.
- **Also fixed:** the weather fix's watchdog read a byte it took for "clock paused"; it is really the game's "cheats used in this save" flag, so in a save where a cheat code was ever typed the watchdog never released a stuck forced weather. It now reads the real clock-stop byte.
- **Credit:** the game addresses for the weather setter, the clock functions and the clock-stop byte come from the public trainer in [SASKOMANDO/SAS-CNF-LARP-LAUNCHER](https://github.com/SASKOMANDO/SAS-CNF-LARP-LAUNCHER) (GPL-3.0-or-later, commit `870c07e`, `crates/larp-hle/src/trainer/cheats.rs`), the same commit fix 11 comes from. We re-checked every one against the game's code before using it.

### Upstream PRs carried here (open upstream, credit to their authors)
| PR | Author | What it fixes |
|---|---|---|
| #2811 | cafeoh, PoPoGH | Black and flickering objects on NVIDIA (stale user data in mesh-shader pipelines) |
| #1818 | setsumi-vrc | Neutral grey instead of zeros for waiting 2D texture slots (stand-in changed here, see fix 8) |
| #1998 | egemego | Cached texture layouts validated against the current resource |
| #2640 | larping-clanker | Descriptor slots of ended views swept (here inside the submit lock, since upstream's #3986 moved the sweep out of it) |
| #2694 | larping-clanker | Mip-drop and mip-upgrade host textures made off the submit thread |
| #3045 | teki-glitch | Loaded-texture detile moved off the game's placing thread (small textures excepted, see fix 8) |
| #2253 | Kisanae | Copy-queue uploads started ahead of `texture_send` |
| #1403 | ZerefDragnee1l | Idle staging arenas capped |
| #3531 | BeegSchmooze (carries vanya890's #2404 and #2410) | GPU faults in water culling and the plane shot: idle LDS reads guarded (shader translation change) |
| #3832 | RomanFama592 | Cube samples with explicit gradients now apply their least mip level (`_cl`) (shader translation change) |
| #2259 | laranjeirajulianoo | Black bands and tiles in phone-camera photos: barriers around the photo copy (fix 13). Carried up to `100e344`; the PR's later commit `9acf461` (fail closed on an out-of-range subresource) is not in this push |

Merged to upstream main after v1.3.0 was cut (so not in the v1.3.0 release), carried here unchanged until the next release:

| PR | Author | What it fixes |
|---|---|---|
| #4434 | aptenstudio | Cold world load: each new shader is compiled once instead of by several workers at the same time (pipeline creation CPU about 14% lower in the PR's measurement) |
| #432 | brunofgmag | Tiled shadow programs translate exactly on 32-lane (NVIDIA) hosts: fixes tile-sized dark squares on foliage and stepped white edges on clothes and heads (shader translation change) |

All four are upstream's own work, not ours.

#3251 (aptenstudio, SSR squares) and #2586 (aptenstudio, tiled shadow edges), carried in our earlier push, are in upstream v1.3.0 now.

### The launcher (`apps/larp-launcher`)
A small Windows app (Rust, egui) that starts this build with the right settings, so you don't need a script.
- **What it does:**
  - Presets: **Morphberry** (our exact play settings), **Balanced** (10–12 GB cards) and **Low-end / 8 GB**. It suggests one from your GPU and RAM. You can save your own profiles.
  - Every option it can set is a real `LARP_*` variable (or `larp.exe run` argument) read by this source. Each has a tooltip: what it does, what it costs, the value we recommend and the file that reads it. The memory fixes are under *Memory & quality*.
  - Before each Play it **backs up your saves** (`<data>\7952987A\saves` to `<Larp folder>\save-backups\launcher-<date-time>`, checked file by file, the newest 10 kept; other folders there are never touched). If the backup fails, the game doesn't start.
  - It refuses to start a second copy while larp is running, writes `logs\<time>-play.log`, and waits for the game to exit.
  - Tools: set the NVIDIA shader cache to 2048 MB (`larp.exe nv-profile --mb 2048`, asks for admin rights), back up the data folder, open the logs.
  - Works with a controller: D-pad or stick moves, A presses, LB/RB switch pages, Start plays.
- **Build** (Rust 1.98 or newer): it is its own Cargo workspace (larp's `Cargo.lock` and CI don't include it).
  ```
  cd apps/larp-launcher
  cargo build --release
  ```
  The exe is `apps/larp-launcher/target/release/larp-launcher.exe`. Optional: set `LAUNCHER_ICON=<path to an .ico>` while building to give the exe and its window your own icon; without it the window uses a drawn sunset tile.
- **Install:** put `larp-launcher.exe` beside `larp.exe`, or in the `Larp` folder above `bin\`. It finds `larp.exe` beside itself or in `bin\`, and the game folder from `game-dir.txt`; you can also set both under *Advanced → Folders*. Its settings go to `launcher.toml` beside it.
- **Steam:** *Add a Game → Add a Non-Steam Game* and pick `larp-launcher.exe`. In its Properties set *Start In* to the launcher's folder. Leave *Launch Options* empty to get the launcher window, or put `--play` there to start the game straight away with your saved settings (no window). The launcher stays open, minimised, until the game exits, so Steam shows you as playing and Steam Input keeps working for the whole session.

### Exact play configuration
These are the settings we play with (4K output). The launcher's Morphberry preset sets exactly these. Replace the `<...>` placeholders with your own folders.

```powershell
$env:LARP_DATA_DIR = '<your save folder>'
$env:LARP_CACHE_DIR = '<your cache folder>'
$env:LARP_DISPLAY_MODE = 'borderless'
$env:LARP_RESOLUTION = '3840x2160'; $env:LARP_UPSCALER = 'dlss'; $env:LARP_UPSCALER_SCALE = '0.667'; $env:LARP_FRAME_RATE = '1000'
$env:LARP_FRAME_GENERATION = '2x'; $env:LARP_FRAME_GENERATOR = 'dlss'; $env:LARP_FG_BACKEND = 'streamline'; $env:LARP_REFLEX = 'on'
$env:LARP_DLSS_PATH = '<path to streamline folder>'
$env:LARP_SHADER_REPLACE = '<path to shader-replace folder>'
$env:LARP_HDR = '1'
$env:LARP_DLSS_NR = '1'; $env:LARP_DLSS_NR_PATH = '<path to ngx folder>'   # NR look is set in F10 (saved), not here
$env:LARP_PIPELINE_WAIT_MS = '8'; $env:LARP_PIPELINE_DROP_GRACE_MS = '1500'; $env:LARP_PSO_PRECOMPILE = '1'
$env:LARP_KEEP_WORLD_LOAD = '1'; $env:LARP_QUAD_PREWARM = '1'
$env:LARP_NO_MODS = '1'; $env:LARP_LOG = 'info'; $env:LARP_PROMPTS = 'xbox'
# then: larp.exe run "<game folder>\game_scarlett_master.exe" --console series-x --execute
```

- The `LARP_MEM_*` fixes aren't set: the four we use are on by default. `LARP_PSO_PRIME` isn't set either: priming is on by default.
- **Optional:** `LARP_DLSS_NR*` (only with a DLSS 5 NR DLL), `LARP_HDR` (only on an HDR display), `LARP_SHADER_REPLACE` (only for the PR #521 shaders below), and `LARP_RESOLUTION` / `LARP_UPSCALER_SCALE` (`0.667` is DLSS Quality at 4K; pick your own).

**One-time steps:**
1. NVIDIA: set the shader heap once with `larp.exe nv-profile --mb 2048` from an admin PowerShell (or the launcher's Tools page).
2. Keep **one fixed exe name** (for example always `larp.exe`) when you swap in a new build. The NVIDIA driver's shader cache and the `nv-profile` setting are tied to the exe name, so a new name starts both from scratch.
3. **Don't clear** the NVIDIA DXCache (`%LOCALAPPDATA%\NVIDIA\DXCache`) between runs. It is what makes later starts fast.
4. The first start after updating to this v1.3.0-based build translates every shader again (upstream changed the cache key; #432, #3531 and #3832 also change translations), and the first start of any new exe compiles at the menu. Wait for the counter to reach 100%. With `LARP_PSO_PRECOMPILE=1`, every start also makes every listed pipeline once at that hold.

### Known issues
- Entering the world still freezes for about a second while the video-memory copy in system memory grows (see the end of fix 12).
- If a TV, phone or SMS screen still goes grey or a video freezes, try `LARP_UNTOLD_ALL=1` and tell us; `LARP_DIAG_SCREENS=1` logs what the slot showed.
- System commit still climbs during long sessions (fix 12); on a machine with little free RAM the page file can still grow after a long play.
- F10 World weather: after choosing types, the weather can stick on "Very foggy", even on "Game's schedule", and not change back for a while. A fix is in progress.
- F10 World time: setting an hour earlier than now advances the clock to that hour the next day, so the game counts a day as passed (daily progress such as workout gains can be lost). Setting a later hour on the same day avoids it.

### Shader fixes from PR #521 (not in this fork)
Our test builds also load the replacement shaders from **PR #521 by ZerefDragnee1l**, which fix water and shadows. Those shaders are not in upstream main, not in this fork, and not our work. To use them:
1. Build that PR's `shaders/replace` folder.
2. Put the compiled `shader-replace` folder beside `larp.exe`, or point `LARP_SHADER_REPLACE` at it.

---

**LarpCity** is a modified version of [VIctory](https://github.com/Marvisak/VIctory), a
compatibility layer that runs an Xbox Series title natively on Windows from
files the user supplies. LarpCity is its own project: it is not CNF's original `larp` ("CNF-Larp", the base it started from, see [Credits](#credits-contributors--license)) and not one of the other forks (`larp-amd`, `VIda-LARP`, `larp-amd-linux`, Darner, ...). A current LarpCity build shows `LarpCity vX.Y.Z` after the game's title in the window's title bar (LarpCity releases before v1.2.4 showed `larp NN fps` with no version; a build you compile yourself shows `LarpCity dev`) and writes a `LarpCity ... larp build vX.Y.Z` line to its log at start. The program and its files keep their names: `larp.exe`, the `Larp\` folder, `settings.ini` and every `LARP_*` variable.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

> **Questions, Saves & Setup Help:** Use **[GitHub Discussions (Q&A)](https://github.com/larpcity/larp/discussions)** or join **[Fluxer](https://fluxer.gg/AIsq2bg7)** (keep **GitHub Issues** for bug reports with `zip-logs`).
>
> **Want to Help Review or Contribute?** Read **[CONTRIBUTING.md](CONTRIBUTING.md)** and check the **[Maintainer & Triage Call (#909)](https://github.com/larpcity/larp/discussions/909)**.
>
> **Radicle P2P Mirror (backup if GitHub is unavailable):** **`rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn`** — browse on **[app.radicle.xyz](https://app.radicle.xyz/nodes/iris.radicle.xyz/rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn)** or clone directly via `rad clone rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn` / `git clone https://iris.radicle.xyz/z2nvNqdyYH5xcH1zYiBKDdUS7C2cn.git`.

---

## Documentation Hub

| Guide | What It Covers |
|---|---|
| **[Releases — Which One Do I Download?](docs/releases.md)** | Stable vs AMD channels, FULL vs UPDATE zips, updating without recompiling shaders, verifying SHA-256 |
| **[Setup, Quick Start & Save Migration](docs/setup-and-quickstart.md)** | Required `Larp\` folder structure, `nv-profile`, VRAM presets (`series-s` vs `series-x`), laptop iGPU fix, save transfers, AmericasLauncher, [MFG Unlocker + Streamline](docs/setup-and-quickstart.md#6-mfg-unlocker-and-streamline-dlss-frame-generation) |
| **[Troubleshooting, Exit Codes & Crash Offsets](docs/troubleshooting-and-crashes.md)** | Instant fixes for `-2005270523`, `-1073741819` (AMD), `-1073740791` (`WaterTarget`), `-2147483645` (`+0x3e42541`, `+0x247af2d`, etc.) |
| **[Controls, Mouse & Keyboard, DualSense & Mods](docs/controls-and-input.md)** | Raw Input mouse capture, default PC action-game keys, custom [`controls.example.ini`](docs/controls.example.ini), native DualSense USB/BT, `mods\` loader |
| **[Community FAQ (Q&A)](docs/faq.md)** | Why RAM/FPS is better (UMA), Ray Tracing & resolution defaults, 5–10 min 8 GB crash fix, Profile Inspector `victory.exe` mistake, building from source |
| **[CLI & Environment Variables Reference](docs/environment-variables.md)** | Every `larp.exe` command and `LARP_*` environment switch |
| **[DLSS 5 Neural Rendering (`DLSS-NR`)](docs/dlss5.md)** | Opt-in NGX Feature 18 setup (RTX 50 official & RTX 40/30/20 `openNR`), `F10 -> DLSS 5`, `F11` / `Ctrl+F11` live A/B split, `dlss5.ini` hot-reload |

---

## <a name="original-stock-source-vs-enhanced-fork"></a>Original Stock Source (CNF) vs. LarpCity

Both the **untouched original `larp` release (`1c2a608`)** and **LarpCity** (our enhanced build, the one this README describes) are preserved in this repository:

| Version | Branch / Release | Direct Source ZIP |
|---|---|---|
| **LarpCity (Recommended)** | [`main`](https://github.com/larpcity/larp/tree/main) / [**Latest Release**](https://github.com/larpcity/larp/releases/latest) | [Download LarpCity Source (.zip)](https://github.com/larpcity/larp/archive/refs/heads/main.zip) |
| **Original Stock `larp` by CNF (`1c2a608`)** | [`stock-original`](https://github.com/larpcity/larp/tree/stock-original) branch / `v1c2a608-stock-original` git tag (archive — not on the Releases page) | [Download Stock Source (.zip)](https://github.com/larpcity/larp/archive/refs/tags/v1c2a608-stock-original.zip) |

---

## 5-Step Quick Start

> **Easiest:** Download the **FULL** zip from [**Releases**](https://github.com/larpcity/larp/releases/latest) (e.g. `larp-v1.1.11-windows-nvidia-FULL.zip`, or `-linux-proton-FULL.zip`; AMD Radeon users use the latest **`-amd`** pre-release such as `v1.1.11-amd`) — it is the complete ready-to-run `Larp\` folder (`configure.cmd`, `series-s.cmd`, `series-x.cmd`, `bin\larp.exe`, `bin\dlss\`, `bin\fsr\`, `bin\D3D12\`, `bin\shader-replace\`). This is LarpCity's complete package: no CNF base package or files from another fork are needed. Extract it, run `configure.cmd` once (point it at your own game folder), then `series-x.cmd` / `series-s.cmd`. The smaller **UPDATE** zip (`~15.7 MB`) is only for people who already have a working `Larp\` folder (it replaces `bin\larp.exe` and keeps saves, settings, and shader cache intact).

1. **Extract the FULL release zip** (or, if updating, extract the UPDATE zip over your existing `Larp\` folder).
2. **Run `configure.cmd`** and select your unpacked game folder (containing `game_scarlett_master.exe` and `.rpf` files).
3. **NVIDIA GPUs — Set Shader Heap once.** In File Explorer, Shift-right-click the extracted folder containing `configure.cmd` and select **Copy as path**. Open **Windows PowerShell as Administrator**, type `cd -LiteralPath ` (including the space), paste the quoted folder path, and press Enter. From that folder run:
   ```powershell
   .\bin\larp.exe nv-profile --mb 2048
   ```
   Use `--mb 1024` for 8–10 GB VRAM cards. Run `.\bin\larp.exe nv-profile` from the same folder to check the setting.
4. **Laptops / CPUs with Integrated Graphics:** Go to **Windows Settings > System > Display > Graphics**, add `Larp\bin\larp.exe`, and set it to **High Performance** (your dedicated GPU).
5. **Launch via `series-s.cmd`** (recommended for 8–12 GB VRAM) or **`series-x.cmd`** (16 GB+ VRAM). **Wait for the shader compilation counter at the top of the window to reach 100%** — keyboard, mouse, and controller input are intentionally held until compilation finishes!

---

## Fast Self-Diagnosis (Most Common Issues)

*(Full details and register/offset tables in **[docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md)**.)*

| Symptom / Error | Cause & Fix |
|---|---|
| **`exit -2005270523`** (`0x887A0005` after loading screen) | **GPU Device Removed.** On NVIDIA, run `& "C:\path\to\Larp\bin\larp.exe" nv-profile --mb 2048` (or `1024`) from **Admin PowerShell**. On 8–12 GB cards, use `series-s.cmd` and set `stream_budget = 2500` in `options.ini`. |
| **`exit -1073741819`** (`0xC0000005` on **AMD RX 9060 XT / 9070 / 9070 XT**) | If the fault is in **`amdxc64.dll`** during shader compilation, update to the newest **Windows AMD** package from the **AMD Radeon [Test]** pre-release and clear `Larp\cache` before relaunching. See [release channels](docs/releases.md#channels). |
| **`exit -1073740791`** (`WaterTarget: no host copy`) | **Wrong GPU or out of VRAM.** Force `Larp\bin\larp.exe` to **High Performance** in Windows Graphics Settings (fixes laptops/iGPUs), launch `series-s.cmd`, and set `stream_budget = 2000` in `options.ini`. |
| **`exit -2147483645`** (`+0x3e42541` in `crashes.log` after title screen) | **Missing texture DB file.** Verify `<game_dir>\data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes) exists — incomplete game dumps sometimes omit the `graphics\` subfolder. |
| **`exit -2147483645`** (`+0x247af2d` at `System Init`, Frame 0) | **Custom output resolution assert.** **Fixed in [v4+](https://github.com/larpcity/larp/releases/latest)** (`2560x1440`, `1920x1080`, `1664x936`, `1280x720` now launch cleanly via legacy UI layout + 2 MiB-aligned UI pool sizing). On older builds, delete `resolution = ...` from `settings.ini`. |
| **`Error: no replacement shaders: none of these folders exists`** | You ran `larp.exe` outside the full Larp package. Place `larp.exe` inside **`Larp\bin\`** next to `shader-replace\`, `dlss\`, and `fsr\`, and launch via `series-s.cmd` / `series-x.cmd`. |
| **Keyboard / Mouse / Controller doesn't respond at startup** | Wait for the pipeline compilation bar at the top of the screen to finish! For DualSense/controllers, also **close Steam and DS4Windows** so they don't hijack the controller. |
| **Where is `controls.ini`? / How to transfer Darner saves?** | `controls.ini` is optional — copy [`docs/controls.example.ini`](docs/controls.example.ini) to `Larp\controls.ini` to customize keys. For saves, copy **both** `saves\` and `storage\` into `Larp\data\7952987A\` ([guide](docs/setup-and-quickstart.md#4-migrating-game-saves-darner--victory--foxhound--larp)). |
| **Missing voice audio on phone calls** | **Fixed in [`v2026.12.05-enhanced-v5`](https://github.com/larpcity/larp/releases/latest) and later releases** — ported `DECODE_CONVERT_OPUS` + `CONVERT_PCM` sample-rate conversion (`xapu.dll`) and XMA2 overlap carry/resume (`acphal.dll`). Update `Larp\bin\larp.exe` to the latest release. |

---

## Reporting Bugs (`larp zip-logs`)

If you hit an issue not covered above, generate a log archive. Before sharing, check file names and contents for personal information. The tool masks common Windows and Linux profile paths in text.

```powershell
& "C:\path\to\Larp\bin\larp.exe" zip-logs
```

Attach the generated `Larp\logs\larp-logs-*.zip` along with your GPU, driver version, CPU, RAM, and launcher (`series-s` / `series-x`) in **[GitHub Issues](https://github.com/larpcity/larp/issues)** or our **[Fluxer Community Channel](https://fluxer.gg/AIsq2bg7)**.

---

## What's Added in LarpCity (Up to v1.1.11 / v1.1.11-amd)

### Recent Release Highlights
- **v1.1.11 (Current Stable — Windows NVIDIA + Linux/Proton, Cache: NONE from `v1.1.7`–`v1.1.10`):**
  - **Hot Drawn-Pipeline Residency (`drawn-pipelines.txt`):** Records only the graphics pipelines actual draws use (zero hot-path lock contention, saved every 20 s and on exit) and keeps that hot subset resident from your 2nd launch onward — eliminating first-use driving hitches on 16–32 GB PCs without needing 64 GB RAM. Includes a built-in 4 GiB Windows commit-headroom OOM guard, `LARP_PRELOAD=1` skip, and `LARP_KEEP_DRAWN_PIPELINES=0` opt-out.
- **v1.1.11-amd (AMD Radeon [Pre-release Test]):**
  - Includes everything from `v1.1.9` + `v1.1.10` + `v1.1.11` (`#819` float null UAV, `drawn-pipelines.txt`, +12% FPS speedups, direct mouse camera, Series S 4K UI cap, auto TAA bypass with FSR, since reverted) **plus**:
  - **Pixel-shader `WaveReadLaneFirst` heap-index scalarization (#906, `LARP_HEAP_FIRST_LANE=1` on Windows AMD):** targets remaining `0x887A0006` low-VA view-heap page faults on RDNA 2/3/4 (`#151`, `#636`, `#430`) without touching compute shaders.
  - **AMD `amdxc64.dll` compiler-crash survival (#669, `LARP_COMPILER_GUARD=1`):** catches parallel compiler access violations (`#208`) on worker threads, records bad keys to `warm-bad.txt`, replaces the worker, and caps default AMD workers at 8.
  - **Opt-in AMD Radeon Anti-Lag 2 (#671, `F10 -> antilag2` or `LARP_ANTILAG2=1`)** and **Windows-only `LARP_NO_LIVE_QUADS` gate (#1039)** fixing `#1087` rainbow glass/glow on RDNA 4 under Linux/Proton.
- **v1.1.10 (Cache: NONE):**
  - **Direct 1:1 mouse camera ON by default** for KBM (`LARP_MOUSE_CAMERA=stick` or `0`/`off` to restore right-stick emulation).
  - **Series S 4K UI overlay swapchain cap (#1071)**, **Series X shorthand sub-4K presets & virtual-HUD UI pool fix (#1024)**, **automatic game TAA bypass with DLSS/FSR/DittoSR (#518, `LARP_KEEP_GAME_TAA=1` opt-out)** (since reverted: under DLSS/FSR/DittoSR the title runs its FidelityFX path instead of TAA2, so there is no second temporal pass to bypass; `taa` at `default` now keeps the title's own value and `LARP_KEEP_GAME_TAA` is gone), **Series S mode 7→6 TAA2 fallback & auto-detected `dlss\`/`fsr\` folders (#444)**, **built-in RTX 40/50 MFG Unlocker `2x`–`6x` (#640)**, **F10 Streamline/larp FG pacing switch (#503)**, **opt-in warmed graphics pipeline residency (#915, `LARP_KEEP_GRAPHICS_PIPELINES=1`, 64 GB+ RAM)**, **bounded parallel DXC builds (#531)**, and 14 maintainer-merged CPU/memory/stability fixes (`#768`, `#778`, `#805`, `#809`, `#911`, `#914`, `#934`, `#939`, `#940`, `#1095`, `#1096`, `#1106`, `#1111`, `#1127`).
- **v1.1.9 (Cache: NONE):**
  - **Measured RTX 3070 Ti A/B speedup:** **+12% median FPS** (`20.9 → 23.4`), **-20% p95** (`60.3 → 48.0 ms`), **-21% p99** (`66.6 → 52.7 ms`), **-41% longest spike** (`714.5 → 420.6 ms`) via once-per-submission buffer uploads, AVX2 shadow diffing, lock-free `RangeSet`, and DirectStorage scratch reuse (`#926`, `#899`, `#820`, `#811`, `#827`, `#868`, `#866`).
  - **RTX 5090 / Blackwell world-entry crash fix (#819)** (typed null UAVs match float channel formats), **8–12 GB VRAM pressure relief (#887, #641 `LARP_KEPT_MIPS_MB=512`)**, stale DLSS history reset (`#590`), and opt-in `LARP_REFLEX_SLEEP=0` (`#871`, `#770`).
- **v1.1.8 (Cache: NONE):**
  - Progressive host RAM leak fixed (`#795`, `#826`), 5-second periodic stutters removed (`#464`, `#497`), audio stutter/crackle fixed (`#515`, `#860` `LARP_AUDIO_LOCK=1`), hybrid-GPU laptop auto-selection (`#852`), DualSense R2 stuck-trigger fix (`#875`), 240Hz+ DSC borderless fix (`#804`), native `5120×1440` (`#508`), reversible F10 performance preset (`#824`), Linux/SteamOS/Proton `#755`/`#738`/`#720`/`#498`, and `v1.1.8-amd` live-quads breakthrough (`#353`/`#430`).
- **v1.1.7:** driver/adapter/PIX-scoped Windows PSO blobs (`#376`), NVIDIA 616.x 40–139 GB `ptxas` OOM leak fix (`#249`/`#452`), RAM-aware 9/12 pipeline workers (~8% faster cold compile) + blob-writer exit flush, configurable `LARP_PIPELINE_CACHE_DIR` / `pipeline_cache_dir` (`#512`), MFG Unlocker auto-Streamline backend (`#492`/`#438`/`#473`), per-minute `memory:` diagnostics (`#468`), Agility SDK loader (`#139`), crash stack-dump/watchdog switches (`#140`), full mouse button mapping, and optional Defender cache exclusion `.bat`.
- **v1.1.3 – v1.1.6:** `#335` BRDF/LUT drop fix, `#240` d16 integer view fix, `#227` dual-heap (1M + 2M) replacement shaders across all channels, `#153` vehicle auto-center & handbrake, `#296` live ultrawide HUD placement/scale, `#247` AMD loop register reduction, `#320`/`#301`/`#306` cross-page shader/readback/hot-path perf, `#309` `LARP_SKIP_INTRO`/`LARP_SKIP_BINK`, `#211` frame-82 audio lock fix, BC7 texture decode fix, native `3440×1440`, tabbed `F10` menu + live Controls editor, black ground tiles & save safety fixes.
- **v1.0.6 – v1.1.2:** FULL ready-to-run zips, FG UI/HUD exclusion, MVFG any-GPU frame gen, Streamline FG, DittoSR, direct 1:1 mouse camera & world-map mouse, first-person view (`F7`), wave64 stall-guard retry, Wine/Proton fixes, phone-call Opus/XMA2 audio fix, custom resolutions (`1440p`/`1080p`/`936p`/`720p`), water mosaic fix, aspect-ratio pillarbox, and 9-language UI localisation.

### Core Built-in Features
- **11-Language UI Localisation (`--lang` / `LARP_LANGUAGE` / `F10` Language Menu):** English, Deutsch, Français, Español, Italiano, Polski, Português (Brasil), Русский, Türkçe, 简体中文, and 繁體中文.
- **Full Mouse & Keyboard + Live `F10 → Controls` Editor (`LARP_CONTROLS=auto|mnk|pad`):** Raw Input mouse look, direct 1:1 camera, world-map mouse, full mouse-button bindings, keyboard driving toggle, and custom `controls.ini`.
- **Native DualSense / DualSense Edge / DualShock 4 HID** (USB & Bluetooth) with rumble, lightbar (`LARP_DS_LIGHTBAR`), adaptive triggers (`LARP_DS_TRIGGERS=1`), and PlayStation / PC keycap prompts (`LARP_PROMPTS=auto|playstation|keys|xbox`).
- **Upscalers & Frame Gen:** DLSS, FSR, DittoSR, MVFG, NVIDIA Streamline FG (`LARP_FG_BACKEND=streamline`, or picked automatically when `LARP_MFG_UNLOCKER=1` and the Streamline files are present), Reflex, HDR10 (`LARP_HDR=1`), live Exposure slider, and `LARP_MFG_UNLOCKER=1`. The multiplier is chosen in the MFG Unlocker menu (Backspace by default), not only in `F10`. Setup: [docs/setup-and-quickstart.md](docs/setup-and-quickstart.md#6-mfg-unlocker-and-streamline-dlss-frame-generation). Opt-in native **DLSS 5 Neural Rendering** (`LARP_DLSS_NR=1`, `F10 -> DLSS 5`, `F11`): [docs/dlss5.md](docs/dlss5.md).
- **Built-in Tools:** `larp nv-profile` (auto NVIDIA shader heap without Profile Inspector), `larp zip-logs` (sanitized log packager), startup hardware/driver advisor, `mods\` DLL/ASI loader, and `LARP_TRAINER=1`.

---

## Building from Source

Requirements: Windows 10/11 x64, Rust (`stable`), Visual Studio 2022 C++ Build Tools, and Windows 10/11 SDK (`dxc.exe`).

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'
cargo test --workspace
cargo build --release -p larp
# Then copy target\release\larp.exe into your Larp\bin\ folder!
```

### Running a source build in place

`cargo build --release -p larp` makes `target\release\larp.exe` and compiles the replacement shaders into `target\shader-replace\`, which `target\release\larp.exe` finds on its own. The other runtime files are redistributable SDK files that are not in this repository; they come with the **FULL** release package. Copying `larp.exe` into a FULL package's `Larp\bin\` (above) gives it all of them. To run `target\release\larp.exe` where it was built, give it each piece:

| Runtime piece | Where `larp.exe` looks | For `target\release\larp.exe` |
|---|---|---|
| Replacement shaders | `LARP_SHADER_REPLACE`, else `shader-replace\` beside `larp.exe`, else the build tree's `target\shader-replace` | Nothing to do: `target\release\larp.exe` finds `target\shader-replace` on its own (#1897). With a custom `CARGO_TARGET_DIR`, set `LARP_SHADER_REPLACE` to that folder's `shader-replace`. Do not point it at `shaders\replace\`: those are the HLSL sources, and every file there is refused. |
| Agility SDK (D3D12 runtime) | `D3D12\D3D12Core.dll` beside `larp.exe` | Copy the package's `bin\D3D12\` folder to `target\release\D3D12\`, or take `D3D12Core.dll` and `d3d12SDKLayers.dll` from `build\native\bin\x64\` of the NuGet package [`Microsoft.Direct3D.D3D12` 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) (the version `apps/larp/src/agility.rs` asks for). Without it, larp runs on Windows' own D3D12 runtime, logs `D3D12 runtime: asking Windows for SDK version ... (no D3D12\D3D12Core.dll beside larp.exe)`, and byte-offset buffer views are off. |
| DLSS | `LARP_DLSS_PATH`, else `dlss\` beside `larp.exe` | Copy the package's `bin\dlss\` to `target\release\dlss\`, or set `LARP_DLSS_PATH` to it. |
| FSR | `LARP_FSR_PATH`, else `fsr\` beside `larp.exe` | Copy the package's `bin\fsr\` to `target\release\fsr\`, or set `LARP_FSR_PATH` to it. With neither, FSR is unavailable. |
| SDL3 (pads, optional) | `LARP_SDL_PATH`'s folder, else `SDL3.dll` beside `larp.exe` | Not in the release package. If you want it (Switch Pro, 8BitDo and generic pads), take `SDL3.dll` from an official SDL 3.4.x or newer Windows x64 release, as in [controls-and-input.md §3](docs/controls-and-input.md#3-other-controllers-via-sdl3-switch-pro-8bitdo-generic-bluetoothusb-pads). Put it in `target\release\`, or set `LARP_SDL_PATH` to its folder. A DualSense read through SDL gets no adaptive triggers or light bar effects. Without it, larp's own backend reads XInput pads and DualSense / DualShock 4 pads over HID. By default it reads the PlayStation pads only while no XInput pad is connected. `LARP_DUALSENSE=1` reads both kinds, and `LARP_DUALSENSE=0` reads no PlayStation pad. |

`larp.exe` links the Visual C++ runtime dynamically (it imports `MSVCP140.dll` and `VCRUNTIME140.dll`). Copied to a PC without the [Visual C++ 2015-2022 x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe), it will not start, so install that there first.

With no DLSS or FSR folder, nothing answers the title's upscaler and its own path runs; on NVIDIA with `series-s` that path can leave the 3D scene black (#81). Give larp the `dlss\` folder (or `LARP_UPSCALER=dlss` with `LARP_DLSS_PATH`) before reporting a black picture from a source build.

A launch from the repository root, in PowerShell:

```powershell
$env:LARP_DLSS_PATH = 'C:\path\to\dlss'      # folder with nvngx_dlss.dll
$env:LARP_UPSCALER  = 'dlss'
& .\target\release\larp.exe run "C:\path\to\game_scarlett_master.exe" --execute --console series-s
```

See **[CONTRIBUTING.md](CONTRIBUTING.md)** for PR rules, CI checks, and how to join our triage/reviewer team.

---

## Credits, Contributors & License

### Upstream Foundations
- **CNF (`larp` commit `1c2a608`, `GPL-3.0-or-later`)** — original `larp` base preserved untouched on the [`stock-original`](https://github.com/larpcity/larp/tree/stock-original) branch.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and contributors (`GPL-3.0-or-later`).
- **[Darner](https://github.com/tyr0nsur/Darner)** and contributors (`GPL-3.0-or-later`) for DualSense HID, button prompts, `nv-profile`, HDR10, exposure, AMD `amdxc64` fixes, phone audio, direct mouse camera, and Z-ROX controller hold.
- **[XCL](https://github.com/ivall/xcl)** by ivall and contributors (`GPL-2.0-only`) as behavioral reference.

### Community Contributors & Maintainers
Huge thanks to everyone whose PRs, debugging, DRED/RGD captures, and hardware testing made LarpCity possible:
- **Core Reviewers, GPU, Shaders, Memory & Stability:** `@vanya890`, `@ZerefDragnee1l`, `@Kal0s-design`, `@weidana678-star`, `@snakeed`, `@erdtreefaithful`, `@yyc160`, `@kadiratesdev`, `@ambrosia-works`, `@Lakanya`, `@smacket-dev`, `@prikhi`, `@SteamEngineAmur`, `@ExzoTikStyle`, `@unluckiestly`, `@mikakod`, `@az1111mb`, `@HolyRoses`, `@DriifterSelf`, `@Logan1h`, `@iws322112`, `@rtho782`, `@kirksw`, `@talfour`, `@Sans0001010`, `@owsware`, `@Bud-Open`, **Mitto** (`drawn-pipelines.txt` hot-PSO residency design).
- **AMD RDNA Debugging, Live-Quads Breakthrough & Community Forks:** `@Dyll-Dot`, `@Skilletz-ttv`, `@Spo7ty`, `@iceboerg00` (`larp-amd`), `@Bov3rs` (`larp-amd`), `@Zelbrad` (`VIda-LARP`), `@StormicK` (`larp-amd-linux`), `@MrStuffnStuff` ([`MrStuffnStuff/larp-amd-linux`](https://github.com/MrStuffnStuff/larp-amd-linux)).
- **Linux / SteamOS / Proton:** `@cadae`, `@r32601366`.
- **Controls, Input, Ultrawide, UI & Localisation:** `@greedtv92`, `@IndianStalker`, `@Kassadd`, `@860776819`, `@Logard0`, `@Lynat1k`, `@Wraithstalker90`, `@H-Bole`, `@Magn-coder`, `@SheppardX`, `@Omnicrash`, `@compl3xity1337`.
- **Fluxer Community Moderators:** **Xinsys** (`Xinsys#6772`) and **NotPecunia** (`9soqko#7988`).

Licensed under **GPL-3.0-or-later**. See [LICENSE](LICENSE).

