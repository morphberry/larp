# Larp DLSS Neural Rendering add-on

## Native DLSS Neural Rendering

The Windows build runs Neural Rendering through NVIDIA NGX after DLSS Super Resolution. Enable DLSS Super Resolution, then open the F10 settings menu and choose **Picture → Upscaler → DLSS 5 neural rendering**. **DLSS 5 strength** controls the intensity from 0 to 1. Both controls apply to the next eligible DLSS frame.

The NVIDIA runtime is supplied separately and is not distributed here. NVIDIA ships it signed in its public **RTX Remix** release: obtain the x64 games release of RTX Remix (tested with 1.6.1) from NVIDIA's official RTX Remix distribution on GitHub, and extract the NVIDIA-signed `nvngx_dlssnr.dll` (tested file version `310.9.16.0`) into a dedicated folder. Set `LARP_DLSS_NR_PATH` to that folder before starting Larp, and leave the signed DLL unmodified. This integration requires an NVIDIA GPU and a driver that supports Neural Rendering.

The HDR path tone-maps the input for NR, then applies the result to the original HDR scene color. The tone-mapping uses the widely-used Narkowicz ACES filmic approximation (Krzysztof Narkowicz, 2016), the same curve NVIDIA RTX Remix uses.

> **Status:** verified with NVIDIA's signed RTX Remix runtime (tested on an RTX 5090, driver 621.40). NGX creates feature 18 at 3840x2160 and records NR output on the D3D12 command list, with a visible change to the image. Without that signed runtime NGX returns `FeatureNotFound`, so the signed `nvngx_dlssnr.dll` described above is required.

## Optional ReShade add-on

ReShade loads `larp-dlss-nr.addon64` into the matching Larp executable. The add-on requests Larp's existing post-DLSS pass through a versioned in-process function. Larp uses the NVIDIA NGX loader and owns the render targets, command list and feature lifetime.

Place the add-on in ReShade's add-on directory for the matching Larp executable. Use ReShade with full add-on support and enable DLSS Super Resolution in Larp. If NVIDIA's compatible runtime needs a search directory, set `LARP_DLSS_NR_PATH` before starting Larp. NGX must accept that runtime. Use a single NR add-on in the process.

The add-on requests NR on the first ReShade frame. To start with NR off, set the following in the global `ReShade.ini`. The Larp in-game setting can change it after startup.

```ini
[Larp.DLSSNR]
Enabled=0
```

`ReShade.log` reports whether Larp is waiting for DLSS, waiting for NR, has refused NR, or has recorded NR output on a D3D12 command list. Larp's runtime log includes the NGX error when creation or evaluation fails. A recorded command list still needs an in-game visual check.

Build from an x64 Developer Command Prompt with the [ReShade add-on API headers](https://github.com/crosire/reshade/tree/v6.0.0/include).

```bat
cmake -S tools\reshade-nr -B target\reshade-nr -A x64 -DRESHADE_INCLUDE=C:\src\reshade\include
cmake --build target\reshade-nr --config Release
cargo build --release -p larp
```
