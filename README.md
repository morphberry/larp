# LarpCity (`larp`)

[![CI](https://github.com/larpcity/larp/actions/workflows/ci.yml/badge.svg)](https://github.com/larpcity/larp/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/larpcity/larp?label=latest%20stable)](https://github.com/larpcity/larp/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

## This fork (Morphberry)

This is Morphberry's fork of LarpCity. It is based on upstream **v1.2.6-rc.1** (`6e1c82a`). On top of that it carries our own fixes for stutter, memory churn and textures, plus several upstream PRs that are still open. Everything below this section is upstream's README, unchanged. Setup, controls and troubleshooting work as described there.

Every fix below says what it changes compared with upstream, why we made it, and how to turn it on or off. The numbers come from our own hand-driven test runs on an RTX 5090 at 4K. Where a fix hasn't been measured on its own yet, it says so.

**Current result:** in a 7-minute play session on this build (before the texture fixes below were added), we measured:
- an average of 34 rendered fps, shown as 68 fps with frame generation 2x;
- 1% low 19.5 fps and 0.1% low 14.4 fps;
- 7.6 hitches per minute of 50–100 ms and 0.3 per minute over 100 ms;
- a worst frame of 103 ms.

### Our fixes

#### 1. Pipeline drop grace
- **Problem:** with a per-frame wait budget, a draw whose pipeline isn't ready is skipped once. The next time it's asked for, it waits in full, which can freeze a frame for hundreds of ms.
- **How it works:** a colour-writing pipeline that is asked for every frame may be skipped again for a short window after its first skip, instead of waiting in full. One-off draws are still skipped only once.
- **Why:** in A/B runs on an earlier build (same exe, hand-driven), pipeline freezes in play went from 4 to 0, and hitches over 100 ms went from 5.0 to 1.9 per minute.
- **Flag:** `LARP_PIPELINE_DROP_GRACE_MS=<ms>`. Default `0` (off, a single skip as upstream). We play with `1500`. Opt-in.
- **Needs:** `LARP_PIPELINE_WAIT_MS` (upstream, default `0` = off). We play with `8`. Without a wait budget there is nothing to skip. The grace continues our closed PR #942.

#### 2. Driver precompile (our open upstream PR #966)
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

#### 4. Keep world-load pipelines (our PR #967, now in upstream)
- **Problem:** pipelines the game creates while a world loads were made and thrown away, then made again at their first draws in the world. In one run, the world's first second made 139 pipelines at their draws, with a 1.6 s frame at world entry.
- **How it works:** pipelines created during the world load are kept once made.
- **Flag:** `LARP_KEEP_WORLD_LOAD=1`. Default `0` (off). We play with `1`. Opt-in.

#### 5. Quad-mask variant prewarm (our PR #970, now in upstream)
- **Problem:** the dithered fade-in variant of a pipeline that no earlier run had drawn was compiled at its first fade-in, taking 0.3–1.8 s each. In one run these were 83 of 93 in-play compiles.
- **How it works:** the fade-in variant is queued for every pipeline that can take it, at start-up. The cost is a longer first hold.
- **Flag:** `LARP_QUAD_PREWARM=1`. Default `0` (off). We play with `1`. Opt-in.

#### 6. Reused read buffers (memory churn)
- **Problem:** every streamed read had its own freshly allocated buffer, freed afterwards. In the first 30 s in a new area that came to 1 GB of texture-read buffers (1,127 allocator commits) and 1.5 GB of DirectStorage buffers (924 commits), each one committed, zeroed and decommitted again.
- **How it works:** read buffers are kept for the next reads instead: up to 64 MiB for texture reads, and one buffer of up to 4 MiB per use per DirectStorage worker. Larger ones are freed as before.
- **Why:** less allocator work while an area streams in. **The effect on frame times is not yet measured on its own.**
- **Flag:** none. Always on.

#### 7. ReadFile read beside
- **Problem:** a synchronous `ReadFile` read straight into game memory and held that memory for the whole disk read. Any change to the game's memory mapping that touched the buffer waited for the drive, with the mapping table held. Every thread's mapping calls, including the frame's, waited while the world streamed in.
- **How it works:** synchronous reads go into a buffer of the reading thread first and are then copied in. Game memory is never held during the disk read. The game sees exactly what the kernel would return.
- **Why:** **not yet measured on its own.** The `larp_gpu::remaps` log line (below) reports the ms per frame that mapping changes spend waiting for reads.
- **Flag:** none. Always on.
- **Log:** `larp_gpu::remaps` at info level is a periodic line with mapping changes per frame and the ms spent waiting for reads. `LARP_LOG=info,larp_gpu::remaps=off` hides it.

#### 8. Texture and screen fixes
- **Problem:** characters sometimes washed out, with shirts going grey and faces turning white for a moment while their texture layers loaded. TV and phone screens turned grey or white.
- **How it works:**
  - A texture slot still waiting for its texture samples #1818's stand-in. Here it has **alpha 0**, and it is read through an **sRGB view** when the game's view is sRGB. A missing decal, makeup or tint layer then adds nothing instead of lightening the surface.
  - Loaded textures of **256 KiB or less** (`DEFER_MIN`, a constant) are detiled immediately instead of through #3045's deferred detile thread. Only large world textures go to that thread.
  - A slot written before its texture's entry exists is made again once, when the entry arrives.
  - A slot that has already shown real content keeps its last texture instead of falling back to the stand-in. A texture waiting for its first display moves to the front of the detile queue.
- **Why:** seen in play. **Not yet measured.** The screens are not fully fixed; see Known issues.
- **Flag:** none. Always on.

#### 9. DLSS 5 Neural Rendering (our PR #3157), panel fix and mix slider
- **Problem fixed in the `F10 -> DLSS 5` panel:** it showed outdated defaults (local tone 0.5, style standard, direct resolve) while NR actually ran with local tone 0.0, natural style and a 0.6 mix. The mix amount also couldn't be set from the panel. The panel now shows what NR runs with and has a **DLSS 5 mix amount** option (0.0–1.0, default 0.6).
- **Flags:**
  - `LARP_DLSS_NR`: `1`/`on`/`true`/`yes` or `0`/`off`/`false`/`no`. Default off. We play with `1`.
  - `LARP_DLSS_NR_PATH=<file or folder>`: where to find a `nvngx_dlssnr.dll` you supply. It is never downloaded, and it is SHA-256 checked before it loads.

  These are the only two NR environment variables; all tuning is in `F10 -> DLSS 5` or `dlss5.ini`.
- **`dlss5.ini` defaults** (beside `settings.ini`, reloaded on save):
  - `preset = B`
  - `style = natural`
  - `intensity = 1.0`
  - `local_tone = 0.0`
  - `local_structure = 0.8`
  - `auto_mask = on`
  - `skin_structure = 0.5`
  - `mask_blend = min`
  - `passes = 1`
  - `color_format = fp16`
  - `blend_mode = mix` (or `direct`, `ratio`)
  - `mix_amount = 0.6`
  - `backend = auto`
  - `allow_unverified = off`

  `F11` turns NR on and off; `Ctrl+F11` shows a split-screen comparison. Full details are in [docs/dlss5.md](docs/dlss5.md).
- **Why:** not a speed fix; it changes the look. We play with it on and tune the look in F10.

#### 10. Vignette and film grain switches (F10 -> Picture)
- **Problem:** some players want the darker screen edges and the film grain gone. Both are changed per shader by hash, so other shaders keep their cached translations.
- **Vignette:** `LARP_VIGNETTE` = `0`/`off`/`false`/`no` or `1`/`on`/`true`/`yes`. **Default off** in this fork (edges left out). Takes effect at the next start.
- **Film grain:** `LARP_FILM_GRAIN` = `0`/`off`, `1`/`cutscenes`/`cutscenes only`, or `2`/`on`. **Default cutscenes only** (grain in cutscenes, none in play). Changes immediately.
- We play with the defaults.

#### 11. Weather fix (by sov87)
- **Problem:** weather that a mission or script forced could stay stuck, and a save's season could lag behind the story.
- **How it works:** forced weather is released and the game's own schedule continues, while a freeze set by a mod is kept. A save's season is moved forward to match the story, and never back.
- **Flags:**
  - `LARP_WEATHER_FIX`: default on; `0`/`off`/`false`/`no` turns it off.
  - `LARP_WEATHER_SEASON_SYNC`: default on; the same values turn it off.

  Both are also in `F10` and apply at the next start. Game build 1.0.2.1 only. We play with the defaults.
- **Credit:** sov87, [larp-weather-fix](https://github.com/sov87/larp-weather-fix) (GPL-3.0-or-later), as carried by SASKOMANDO/SAS-CNF-LARP-LAUNCHER 1.3 (`870c07e`).

#### HDR (upstream, as we use it)
- `LARP_HDR=1` turns HDR10 on. Windows must be in HDR mode, otherwise it falls back to SDR.
- `LARP_HDR_PAPER_WHITE`: the brightness of the menus and HUD in nits. Default `150`, range `80`–`500`.
- `LARP_HDR_MAX_NITS`: overrides the display's peak brightness (`200`–`10000`). By default it is read from the display.
- **Tip:** for a brighter picture, raise **F10 -> Picture -> Exposure (EV)** (or set `LARP_EXPOSURE`). It multiplies the image, so it brightens without lifting the blacks.

### Upstream PRs carried here (open upstream, credit to their authors)
| PR | Author | What it fixes |
|---|---|---|
| #2811 | cafeoh, PoPoGH | Black and flickering objects on NVIDIA (stale user data in mesh-shader pipelines) |
| #3251 | aptenstudio | SSR reflections resolving in 4x4 squares |
| #2586 | aptenstudio | Stair-stepped tiled shadow edges on 32-lane NVIDIA |
| #1818 | setsumi-vrc | Neutral grey instead of zeros for waiting 2D texture slots (stand-in changed here, see fix 8) |
| #1998 | egemego | Cached texture layouts validated against the current resource |
| #2640 | larping-clanker | Descriptor slots of ended views swept |
| #2694 | larping-clanker | Mip-drop and mip-upgrade host textures made off the submit thread |
| #3045 | teki-glitch | Loaded-texture detile moved off the game's placing thread (small textures excepted, see fix 8) |
| #2253 | Kisanae | Copy-queue uploads started ahead of `texture_send` |
| #1403 | ZerefDragnee1l | Idle staging arenas capped |

### Exact play configuration
These are the settings we play with (RTX 5090, 4K output). Replace the `<...>` placeholders with your own folders.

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
$env:LARP_NO_MODS = '1'; $env:LARP_LOG = 'info'
```

- **Optional:** `LARP_DLSS_NR*` (only with a DLSS 5 NR DLL), `LARP_HDR` (only on an HDR display), `LARP_SHADER_REPLACE` (only for the PR #521 shaders below), and `LARP_RESOLUTION` / `LARP_UPSCALER_SCALE` (`0.667` is DLSS Quality at 4K; pick your own).
- `LARP_PSO_PRIME` isn't set: priming is on by default.

**One-time steps:**
1. NVIDIA: set the shader heap once with `larp.exe nv-profile --mb 2048` from an admin PowerShell (see the Quick Start below).
2. Keep **one fixed exe name** (for example always `larp.exe`) when you swap in a new build. The NVIDIA driver's shader cache and the `nv-profile` setting are tied to the exe name, so a new name starts both from scratch.
3. **Don't clear** the NVIDIA DXCache (`%LOCALAPPDATA%\NVIDIA\DXCache`) between runs. It is what makes later starts fast.
4. The first launch of a new exe compiles its shaders at the menu, which takes longer. Wait for the counter to reach 100%. With `LARP_PSO_PRECOMPILE=1`, every start also makes every listed pipeline once at that hold.

### Known issues
- TV and phone screens can intermittently stay grey, sometimes for a whole video segment. Under investigation.
- Entering the world can still freeze for about a second while Windows pages memory back in.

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

