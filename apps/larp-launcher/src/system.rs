//! The machine: where things are (launcher, larp.exe, the Larp folder, the game), what
//! build larp.exe is, and the GPU and RAM.

use std::path::{Path, PathBuf};

use crate::options::Hardware;

/// The folder of the launcher exe.
pub fn launcher_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `larp.exe` as configured, else beside the launcher, else in `bin\` under it.
pub fn larp_exe(configured: &str) -> PathBuf {
    if !configured.trim().is_empty() {
        return PathBuf::from(configured.trim());
    }
    let dir = launcher_dir();
    let beside = dir.join("larp.exe");
    if beside.exists() {
        return beside;
    }
    let bin = dir.join("bin").join("larp.exe");
    if bin.exists() { bin } else { beside }
}

/// The Larp folder (holding `bin\`, `cache\`, `data\`, `logs\`, `game-dir.txt`) for a
/// `larp.exe`: the parent of its folder when that is named `bin`, else its own folder.
pub fn larp_root(exe: &Path) -> PathBuf {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin"))
        && let Some(parent) = dir.parent()
    {
        return parent.to_path_buf();
    }
    dir
}

/// The game folder: as configured, else the first line of `<root>\game-dir.txt`.
pub fn game_dir(configured: &str, root: &Path) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        return Some(PathBuf::from(configured.trim()));
    }
    let text = std::fs::read_to_string(root.join("game-dir.txt")).ok()?;
    let line = text.trim_start_matches('\u{feff}').lines().next()?.trim().trim_matches('"');
    let line = line.trim_end_matches(['\\', '/']);
    (!line.is_empty()).then(|| PathBuf::from(line))
}

pub const GAME_EXE: &str = "game_scarlett_master.exe";

/// The folders the upstream launchers set, for a Larp folder `root`: cache and data
/// always (created at launch), DLSS / FSR / shader-replace only where they exist.
pub fn base_env(root: &Path) -> Vec<(String, String)> {
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut env = vec![
        ("LARP_CACHE_DIR".to_string(), s(root.join("cache"))),
        ("LARP_DATA_DIR".to_string(), s(root.join("data"))),
    ];
    for (var, sub) in [("LARP_DLSS_PATH", "dlss"), ("LARP_FSR_PATH", "fsr"), ("LARP_SHADER_REPLACE", "shader-replace")] {
        let p = root.join("bin").join(sub);
        if p.is_dir() {
            env.push((var.to_string(), s(p)));
        }
    }
    env
}

/// The build of `larp.exe`: the first line of `BUILD.txt` (beside it, else in the Larp
/// folder) and the start of its SHA-256.
#[derive(Clone, Debug, Default)]
pub struct BuildInfo {
    pub found: bool,
    pub note: Option<String>,
    pub sha: Option<String>,
}

pub fn build_info(exe: &Path) -> BuildInfo {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    if !exe.is_file() {
        return BuildInfo::default();
    }
    let root = larp_root(exe);
    let note = [exe.with_file_name("BUILD.txt"), root.join("BUILD.txt")]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(60).collect()));
    let sha = std::fs::File::open(exe).ok().and_then(|mut f| {
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => h.update(&buf[..n]),
                Err(_) => return None,
            }
        }
        let d = h.finalize();
        Some(d.iter().take(4).map(|b| format!("{b:02x}")).collect::<String>())
    });
    BuildInfo { found: true, note, sha }
}

// ------------------------------------------------------------------------------- hardware

#[cfg(windows)]
pub fn hardware() -> Hardware {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut hw = Hardware::default();
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `ms` is a properly sized MEMORYSTATUSEX with dwLength set.
    if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok() {
        hw.ram = Some(ms.ullTotalPhys);
    }
    // SAFETY: plain DXGI factory creation and adapter enumeration; all out-params are owned.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                    continue;
                }
                let vram = desc.DedicatedVideoMemory as u64;
                if hw.vram.is_some_and(|v| v >= vram) {
                    continue;
                }
                let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                hw.gpu = Some(String::from_utf16_lossy(&desc.Description[..len]).trim().to_string());
                hw.vendor_id = Some(desc.VendorId);
                hw.vram = Some(vram);
            }
        }
    }
    hw
}

#[cfg(not(windows))]
pub fn hardware() -> Hardware {
    let sysctl = |key: &str| {
        std::process::Command::new("sysctl")
            .args(["-n", key])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let ram = sysctl("hw.memsize").and_then(|s| s.parse().ok());
    let gpu = sysctl("machdep.cpu.brand_string").map(|c| format!("{c} GPU (unified memory)"));
    Hardware { gpu, vendor_id: None, vram: None, ram }
}

/// Restores this process's top-level window (or asks it to close) straight through
/// Win32, for when the game exits while the launcher is minimised.
#[cfg(windows)]
pub fn wake_own_window(close: bool) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindow,
        WM_CLOSE,
    };
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> windows::core::BOOL {
        let mut pid = 0u32;
        // SAFETY: `found` is the &mut Vec passed to EnumWindows below, alive for the call.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd).as_bool() {
                (*(found.0 as *mut Vec<HWND>)).push(hwnd);
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: plain Win32 calls on our own windows.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut Vec<HWND> as isize));
        for hwnd in found {
            if close {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            } else {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn wake_own_window(_close: bool) {}

/// An error box for `--play`, which has no window of its own.
#[cfg(windows)]
pub fn message_box(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (t, m) = (wide(title), wide(text));
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
pub fn message_box(title: &str, text: &str) {
    eprintln!("{title}: {text}");
}

pub fn gib(bytes: u64) -> String {
    let g = bytes as f64 / crate::options::GIB as f64;
    if g >= 10.0 { format!("{g:.0} GB") } else { format!("{g:.1} GB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_above_bin() {
        assert_eq!(larp_root(Path::new("/x/Larp/bin/larp.exe")), PathBuf::from("/x/Larp"));
        assert_eq!(larp_root(Path::new("/x/Larp/larp.exe")), PathBuf::from("/x/Larp"));
    }

    #[test]
    fn game_dir_reads_the_upstream_file() {
        let dir = std::env::temp_dir().join(format!("larp-launcher-gd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game-dir.txt"), "\u{feff}\"D:\\Games\\Title\\\"\r\n").unwrap();
        assert_eq!(game_dir("", &dir), Some(PathBuf::from("D:\\Games\\Title")));
        assert_eq!(game_dir(" E:/g ", &dir), Some(PathBuf::from("E:/g")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
