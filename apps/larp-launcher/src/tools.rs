//! Play, and the one-time setup tools. Long work runs on a thread and reports into a
//! shared [`Job`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct JobState {
    pub running: bool,
    pub ok: Option<bool>,
    pub title: String,
    pub output: String,
    /// The last run asked for administrator rights it did not have.
    pub wants_admin: bool,
}

pub type Job = Arc<Mutex<JobState>>;

fn set(job: &Job, f: impl FnOnce(&mut JobState)) {
    if let Ok(mut s) = job.lock() {
        f(&mut s);
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn run_captured(exe: &Path, args: &[&str]) -> std::io::Result<(bool, String)> {
    let out = quiet(Command::new(exe).args(args).stdin(Stdio::null())).output()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err);
    }
    Ok((out.status.success(), text))
}

/// `larp.exe nv-profile --mb <mb>`, then `larp.exe nv-profile` to read it back.
pub fn nv_profile(job: Job, ctx: eframe::egui::Context, exe: PathBuf, mb: u32, elevated: bool) {
    set(&job, |s| {
        *s = JobState { running: true, title: format!("NVIDIA shader cache → {mb} MB"), ..Default::default() };
    });
    std::thread::spawn(move || {
        let mbs = mb.to_string();
        let mut log = format!("> larp.exe nv-profile --mb {mb}{}\n", if elevated { "  (as administrator)" } else { "" });
        let first = if elevated {
            run_elevated(&exe, &["nv-profile", "--mb", &mbs]).map(|code| (code == 0, format!("exit code {code}\n")))
        } else {
            run_captured(&exe, &["nv-profile", "--mb", &mbs])
        };
        let (ok, text) = match first {
            Ok(r) => r,
            Err(e) => (false, format!("could not start larp.exe: {e}\n")),
        };
        log.push_str(&text);
        let lower = text.to_ascii_lowercase();
        let wants_admin = !ok && (lower.contains("admin") || lower.contains("access") || lower.contains("elevat"));
        log.push_str("\n> larp.exe nv-profile\n");
        match run_captured(&exe, &["nv-profile"]) {
            Ok((_, t)) => log.push_str(&t),
            Err(e) => log.push_str(&format!("could not start larp.exe: {e}\n")),
        }
        let set_ok = ok || log.contains(&format!("{mb} MiB"));
        set(&job, |s| {
            s.running = false;
            s.ok = Some(set_ok);
            s.output = log;
            s.wants_admin = wants_admin && !set_ok;
        });
        ctx.request_repaint();
    });
}

#[cfg(windows)]
fn run_elevated(exe: &Path, args: &[&str]) -> std::io::Result<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::PCWSTR;

    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params = wide(&args.join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: every string outlives the call; hProcess is closed below.
    unsafe {
        ShellExecuteExW(&mut info).map_err(std::io::Error::other)?;
        if info.hProcess.is_invalid() {
            return Ok(0);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        Ok(code)
    }
}

#[cfg(not(windows))]
fn run_elevated(_exe: &Path, _args: &[&str]) -> std::io::Result<u32> {
    Err(std::io::Error::other("administrator rights are only asked for on Windows"))
}

/// Copies `data` to `<root>\backups\data-<timestamp>` (reads `data` only).
pub fn backup_saves(job: Job, ctx: eframe::egui::Context, data: PathBuf, root: PathBuf) {
    set(&job, |s| *s = JobState { running: true, title: "Back up saves".into(), ..Default::default() });
    std::thread::spawn(move || {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let dest = root.join("backups").join(format!("data-{stamp}"));
        let result = if !data.is_dir() {
            Err(std::io::Error::other(format!("no data folder at {}", data.display())))
        } else if is_within(&dest, &data) {
            Err(std::io::Error::other(format!("{} is inside the data folder; not copying into itself", dest.display())))
        } else {
            copy_tree(&data, &dest)
        };
        let (ok, output) = match result {
            Ok((files, bytes)) => (
                true,
                format!("Copied {files} files ({:.1} MB)\nfrom {}\nto   {}", bytes as f64 / 1e6, data.display(), dest.display()),
            ),
            Err(e) => (false, format!("Backup failed: {e}")),
        };
        set(&job, |s| {
            s.running = false;
            s.ok = Some(ok);
            s.output = output;
        });
        ctx.request_repaint();
    });
}

pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<(u64, u64)> {
    std::fs::create_dir_all(to)?;
    let (mut files, mut bytes) = (0, 0);
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let (f, b) = copy_tree(&entry.path(), &target)?;
            files += f;
            bytes += b;
        } else if kind.is_file() {
            bytes += std::fs::copy(entry.path(), &target)?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

/// Opens a folder in the file manager (created first if missing).
pub fn open_folder(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let program = "xdg-open";
    Command::new(program).arg(path).spawn().map(|_| ())
}

/// Starts `larp.exe` with the environment and arguments; output goes to
/// `<root>\logs\larp-launcher-<timestamp>.log`. Returns the log path.
/// The old PowerShell play script's backup stamp and log stamp: `yyyy-MM-dd_HH-mm-ss`.
pub const STAMP: &str = "%Y-%m-%d_%H-%M-%S";

pub fn stamp_now() -> String {
    chrono::Local::now().format(STAMP).to_string()
}

fn has_stamp(name: &str) -> bool {
    name.get(..19).is_some_and(|s| chrono::NaiveDateTime::parse_from_str(s, STAMP).is_ok())
}

/// A path as absolute, lower-case components with `.` and `..` folded; links resolved
/// through its nearest existing ancestor.
fn norm(p: &Path) -> Vec<String> {
    use std::path::Component;
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut real = abs.clone();
    let mut rest = Vec::new();
    while !real.exists() {
        match (real.file_name().map(|n| n.to_os_string()), real.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                real = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut full = std::fs::canonicalize(&real).unwrap_or(real);
    for n in rest.into_iter().rev() {
        full.push(n);
    }
    let mut out: Vec<String> = Vec::new();
    for c in full.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str().to_string_lossy().to_lowercase()),
        }
    }
    out
}

/// `child` is `parent` or lies inside it (case-insensitive, links resolved).
pub fn is_within(child: &Path, parent: &Path) -> bool {
    let (c, p) = (norm(child), norm(parent));
    c.len() >= p.len() && c[..p.len()] == p[..]
}

/// Every file under `dir`: relative path -> (bytes, SHA-256).
fn manifest(dir: &Path) -> std::io::Result<std::collections::BTreeMap<String, (u64, [u8; 32])>> {
    use sha2::{Digest, Sha256};
    fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, (u64, [u8; 32])>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(base, &entry.path(), out)?;
            } else if kind.is_file() {
                let bytes = std::fs::read(entry.path())?;
                let rel = entry.path().strip_prefix(base).unwrap_or(&entry.path()).to_string_lossy().into_owned();
                out.insert(rel, (bytes.len() as u64, Sha256::digest(&bytes).into()));
            }
        }
        Ok(())
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

/// The launcher's own automatic backups are `launcher-<stamp>`; the old PowerShell play script's plain `<stamp>`
/// folders and anything else in the backup folder are never counted or deleted.
pub const BACKUP_PREFIX: &str = "launcher-";

fn own_backup(name: &str) -> bool {
    name.strip_prefix(BACKUP_PREFIX).is_some_and(|rest| rest.len() == 19 && has_stamp(rest))
}

/// Where the game keeps its saves under the data folder: `<data>\7952987A\saves`
/// (`larp_hle::runtime::Title::saves`, title id from the game's MicrosoftGame.config).
pub fn saves_dir(data: &Path) -> PathBuf {
    data.join("7952987A").join("saves")
}

/// The old PowerShell play script's backup folder: `<Larp folder>\save-backups`.
pub fn backups_dir(root: &Path) -> PathBuf {
    root.join("save-backups")
}

#[derive(Debug, PartialEq)]
pub enum PreBackup {
    Copied { dest: PathBuf, files: u64, bytes: u64, pruned: usize },
    /// No saves folder yet (a first start): nothing to back up.
    NoSaves(PathBuf),
}

/// The backup before every Play. Reads the saves folder only. Copies
/// `<data>\7952987A\saves` to `<backups>\launcher-<stamp>`, checks the copy file by file
/// (count, bytes and SHA-256), and only then deletes the oldest `launcher-<stamp>` folders
/// beyond `keep`. Any error means: do not start.
pub fn backup_before_play(data: &Path, backups: &Path, keep: usize, stamp: &str) -> std::io::Result<PreBackup> {
    let saves = saves_dir(data);
    if !saves.is_dir() {
        return Ok(PreBackup::NoSaves(saves));
    }
    if is_within(backups, &saves) || is_within(&saves, backups) {
        return Err(std::io::Error::other(format!(
            "the backup folder {} and the saves folder {} overlap",
            backups.display(),
            saves.display()
        )));
    }
    let dest = backups.join(format!("{BACKUP_PREFIX}{stamp}"));
    if dest.exists() {
        return Err(std::io::Error::other(format!("{} already exists", dest.display())));
    }
    let before = manifest(&saves)?;
    let (files, bytes) = copy_tree(&saves, &dest)?;
    let copy = manifest(&dest)?;
    let want_bytes: u64 = before.values().map(|(b, _)| b).sum();
    if copy != before || files != before.len() as u64 || bytes != want_bytes {
        return Err(std::io::Error::other(format!(
            "the copy in {} does not match the saves ({} files / {} bytes vs {} / {}); kept, nothing deleted",
            dest.display(),
            copy.len(),
            copy.values().map(|(b, _)| b).sum::<u64>(),
            before.len(),
            want_bytes
        )));
    }
    let pruned = prune_own_backups(backups, &saves, keep.max(1))?;
    Ok(PreBackup::Copied { dest, files, bytes, pruned })
}

/// Deletes the oldest `launcher-<stamp>` folders in `backups` beyond `keep`. Nothing else.
fn prune_own_backups(backups: &Path, saves: &Path, keep: usize) -> std::io::Result<usize> {
    let mut names: Vec<String> = std::fs::read_dir(backups)?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| own_backup(n))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    let mut removed = 0;
    for n in names.iter().skip(keep) {
        let p = backups.join(n);
        if is_within(&p, saves) || is_within(saves, &p) {
            continue;
        }
        std::fs::remove_dir_all(p)?;
        removed += 1;
    }
    Ok(removed)
}

/// The newest `keep` stamped log files (`<stamp>-play.log`, `<stamp>-out.log`, as
/// the old PowerShell play script) stay; older stamped files go. Other files are never touched.
fn prune_logs(dir: &Path, keep: usize) -> std::io::Result<usize> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Ok(0) };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| has_stamp(n) && n.ends_with(".log"))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    let old = names.get(keep..).unwrap_or_default();
    for n in old {
        std::fs::remove_file(dir.join(n))?;
    }
    Ok(old.len())
}

/// Process ids whose exe file name is `name` (any case). Windows only; empty elsewhere.
#[cfg(windows)]
pub fn running(name: &str) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut pids = Vec::new();
    // SAFETY: plain ToolHelp walk over a snapshot handle we own and close.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(name) {
                pids.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    pids
}

#[cfg(not(windows))]
pub fn running(_name: &str) -> Vec<u32> {
    Vec::new()
}

/// The started game: a direct child of the launcher.
pub struct Game {
    pid: u32,
    #[cfg(windows)]
    process: isize,
    #[cfg(not(windows))]
    child: std::process::Child,
}

impl Game {
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Blocks until the game exits; its exit code.
    #[cfg(windows)]
    pub fn wait(mut self) -> std::io::Result<i32> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
        let h = HANDLE(self.process as *mut core::ffi::c_void);
        let mut code = 0u32;
        // SAFETY: `process` is our open process handle; closed by Drop.
        unsafe {
            WaitForSingleObject(h, INFINITE);
            GetExitCodeProcess(h, &mut code).map_err(std::io::Error::other)?;
        }
        self.close();
        Ok(code as i32)
    }

    #[cfg(not(windows))]
    pub fn wait(mut self) -> std::io::Result<i32> {
        Ok(self.child.wait()?.code().unwrap_or(-1))
    }

    #[cfg(windows)]
    fn close(&mut self) {
        if self.process != 0 {
            // SAFETY: closing our own handle once.
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(self.process as *mut _)) };
            self.process = 0;
        }
    }
}

#[cfg(windows)]
impl Drop for Game {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct Launched {
    pub game: Game,
    pub play_log: PathBuf,
    pub out_log: PathBuf,
}

/// Starts `exe` in `work_dir` with the launcher's environment, every inherited LARP_*
/// removed and `env` added. Creates only the cache and data folders the env names (the
/// data folder itself, never anything inside it) and `logs`. As the old PowerShell play script: stderr goes to
/// `logs\<stamp>-play.log`, stdout to `logs\<stamp>-out.log`, and before the start only
/// the newest `keep_logs` stamped log files stay.
pub fn launch(
    exe: &Path,
    work_dir: &Path,
    logs: &Path,
    keep_logs: usize,
    args: &[String],
    env: &[(String, String)],
) -> std::io::Result<Launched> {
    for (k, v) in env {
        if k == "LARP_CACHE_DIR" || k == "LARP_DATA_DIR" {
            std::fs::create_dir_all(v)?;
        }
    }
    std::fs::create_dir_all(logs)?;
    prune_logs(logs, keep_logs)?;
    let (play_log, out_log) = log_names(logs, &stamp_now());
    let err = std::fs::File::create(&play_log)?;
    let out = std::fs::File::create(&out_log)?;
    let mut block: Vec<(String, String)> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .filter(|(k, _)| !k.to_ascii_uppercase().starts_with("LARP_"))
        .collect();
    block.extend(env.iter().cloned());
    let game = spawn(exe, args, work_dir, &block, out, err)?;
    Ok(Launched { game, play_log, out_log })
}

fn log_names(logs: &Path, stamp: &str) -> (PathBuf, PathBuf) {
    (logs.join(format!("{stamp}-play.log")), logs.join(format!("{stamp}-out.log")))
}

/// One argument quoted the way CreateProcess / the MSVC runtime split a command line.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            c => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The command line the old PowerShell play script's Start-Process builds: the quoted exe, then the arguments.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn command_line(exe: &Path, args: &[String]) -> String {
    std::iter::once(format!("\"{}\"", exe.display())).chain(args.iter().map(|a| quote_arg(a))).collect::<Vec<_>>().join(" ")
}

/// The UTF-16 environment block CreateProcessW takes: `K=V\0` sorted by name (any case), `\0`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn env_block(vars: &[(String, String)]) -> Vec<u16> {
    let mut vars: Vec<&(String, String)> = vars.iter().collect();
    vars.sort_by_key(|(k, _)| k.to_uppercase());
    vars.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    let mut block: Vec<u16> = Vec::new();
    for (k, v) in vars {
        block.extend(format!("{k}={v}").encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// CreateProcessW exactly as Windows PowerShell's `Start-Process -WindowStyle Normal
/// -RedirectStandardOutput/-Error` (the old PowerShell play script): handles inherited, CREATE_NEW_CONSOLE |
/// CREATE_UNICODE_ENVIRONMENT, STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW with
/// SW_SHOWNORMAL, stdin = our own stdin. No job, no detaching, no new process group: the
/// game stays a direct child of the launcher, inside whatever job Steam put us in.
#[cfg(windows)]
fn spawn(exe: &Path, args: &[String], work_dir: &Path, vars: &[(String, String)], out: std::fs::File, err: std::fs::File) -> std::io::Result<Game> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
    use windows::Win32::System::Threading::{
        CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES,
        STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, PWSTR};

    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let mut cmd = wide(&command_line(exe, args));
    let dir = wide(&work_dir.to_string_lossy());
    let block = env_block(vars);
    let (h_out, h_err) = (HANDLE(out.as_raw_handle()), HANDLE(err.as_raw_handle()));
    // SAFETY: the handles are open files we own until after CreateProcessW; every buffer
    // outlives the call; the thread handle is closed and the process handle kept in Game.
    unsafe {
        SetHandleInformation(h_out, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT).map_err(std::io::Error::other)?;
        SetHandleInformation(h_err, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT).map_err(std::io::Error::other)?;
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
            wShowWindow: SW_SHOWNORMAL.0 as u16,
            hStdInput: GetStdHandle(STD_INPUT_HANDLE).unwrap_or_default(),
            hStdOutput: h_out,
            hStdError: h_err,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            true,
            CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            Some(block.as_ptr() as *const core::ffi::c_void),
            PCWSTR(dir.as_ptr()),
            &si,
            &mut pi,
        )
        .map_err(std::io::Error::other)?;
        let _ = CloseHandle(pi.hThread);
        Ok(Game { pid: pi.dwProcessId, process: pi.hProcess.0 as isize })
    }
}

/// Elsewhere (the Mac, for development): a plain child.
#[cfg(not(windows))]
fn spawn(exe: &Path, args: &[String], work_dir: &Path, vars: &[(String, String)], out: std::fs::File, err: std::fs::File) -> std::io::Result<Game> {
    let child = Command::new(exe)
        .args(args)
        .current_dir(work_dir)
        .env_clear()
        .envs(vars.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()?;
    Ok(Game { pid: child.id(), child })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_tree_copies_nested_files() {
        let base = std::env::temp_dir().join(format!("larp-launcher-copy-{}", std::process::id()));
        let src = base.join("data/7952987A/saves");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.sav"), b"12345").unwrap();
        std::fs::write(base.join("data/top.txt"), b"x").unwrap();
        let (files, bytes) = copy_tree(&base.join("data"), &base.join("backup")).unwrap();
        assert_eq!((files, bytes), (2, 6));
        assert_eq!(std::fs::read(base.join("backup/7952987A/saves/a.sav")).unwrap(), b"12345");
        std::fs::remove_dir_all(&base).ok();
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("larp-launcher-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Every file under `dir` with its bytes, for before/after comparisons.
    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut m: Vec<(String, Vec<u8>)> = manifest(dir)
            .unwrap()
            .keys()
            .map(|k| (k.clone(), std::fs::read(dir.join(k)).unwrap()))
            .collect();
        m.sort();
        m
    }

    /// A play folder like ours: save\7952987A\saves with a nested save, the old PowerShell play script's
    /// own stamped backups and a hand-made one.
    fn play_folder(base: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let (root, data) = (base.join("play"), base.join("play/save"));
        let saves = saves_dir(&data);
        std::fs::create_dir_all(saves.join("0009/Player/v17")).unwrap();
        std::fs::write(saves.join("0009/Player/v17/0"), b"slot zero").unwrap();
        std::fs::write(saves.join("0009/Player/v17/manifest"), b"m").unwrap();
        std::fs::write(data.join("7952987A/settings.ini"), b"not a save").unwrap();
        let bk = backups_dir(&root);
        for d in 1..=12 {
            std::fs::create_dir_all(bk.join(format!("2026-12-{d:02}_10-00-00"))).unwrap();
        }
        std::fs::create_dir_all(bk.join("pre-launcher-20261209")).unwrap();
        (root, data, bk)
    }

    #[test]
    fn pre_play_backup_copies_checks_and_rotates_only_its_own_folders() {
        let base = scratch("prebackup");
        let (_root, data, bk) = play_folder(&base);
        let saves_before = snapshot(&saves_dir(&data));
        for d in 1..=11 {
            std::fs::create_dir_all(bk.join(format!("launcher-2026-12-{d:02}_09-00-00"))).unwrap();
        }
        let r = backup_before_play(&data, &bk, 10, "2026-12-20_12-00-00").unwrap();
        let dest = bk.join("launcher-2026-12-20_12-00-00");
        assert_eq!(r, PreBackup::Copied { dest: dest.clone(), files: 2, bytes: 10, pruned: 2 });
        assert_eq!(snapshot(&dest), saves_before, "the copy is the saves folder, byte for byte");
        assert!(!dest.join("settings.ini").exists(), "only the saves folder");
        // Only the launcher's two oldest went; the old PowerShell play script's 12 and the hand-made one stay.
        assert!(!bk.join("launcher-2026-12-01_09-00-00").exists() && !bk.join("launcher-2026-12-02_09-00-00").exists());
        assert!(bk.join("launcher-2026-12-03_09-00-00").exists());
        for d in 1..=12 {
            assert!(bk.join(format!("2026-12-{d:02}_10-00-00")).exists());
        }
        assert!(bk.join("pre-launcher-20261209").exists());
        // The saves folder is untouched.
        assert_eq!(snapshot(&saves_dir(&data)), saves_before);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn rotation_never_touches_the_saves_folder() {
        let base = scratch("rotation");
        let (_root, data, bk) = play_folder(&base);
        let saves = saves_dir(&data);
        // Saves-folder entries named like the launcher's own backups must survive rotation.
        std::fs::create_dir_all(saves.join("launcher-2026-01-01_00-00-00")).unwrap();
        std::fs::write(saves.join("launcher-2026-01-01_00-00-00/x"), b"keep").unwrap();
        let before = snapshot(&saves);
        for _ in 0..3 {
            for d in 1..=15 {
                std::fs::create_dir_all(bk.join(format!("launcher-2026-11-{d:02}_09-00-00"))).unwrap();
            }
            assert_eq!(prune_own_backups(&bk, &saves, 1).unwrap(), 14);
            // Rotation pointed at the saves folder itself refuses to delete in it.
            assert_eq!(prune_own_backups(&saves, &saves, 0).unwrap(), 0);
        }
        assert_eq!(snapshot(&saves), before);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_failed_backup_blocks_play_and_deletes_nothing() {
        let base = scratch("failed");
        let (_root, data, bk) = play_folder(&base);
        let saves = saves_dir(&data);
        let before = snapshot(&saves);
        for d in 1..=11 {
            std::fs::create_dir_all(bk.join(format!("launcher-2026-12-{d:02}_09-00-00"))).unwrap();
        }
        // A file where the new backup folder must go: the copy fails.
        std::fs::write(bk.join("launcher-2026-12-20_12-00-00"), b"x").unwrap();
        assert!(backup_before_play(&data, &bk, 10, "2026-12-20_12-00-00").is_err());
        // A backup folder that cannot be made (a file in its place) fails too.
        let blocked = base.join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        assert!(backup_before_play(&data, &blocked, 10, "2026-12-20_12-00-01").is_err());
        // Nothing was rotated away and the saves are as they were.
        for d in 1..=11 {
            assert!(bk.join(format!("launcher-2026-12-{d:02}_09-00-00")).exists());
        }
        assert_eq!(snapshot(&saves), before);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_backup_folder_inside_the_saves_folder_is_rejected() {
        let base = scratch("inside");
        let (_root, data, _bk) = play_folder(&base);
        let saves = saves_dir(&data);
        let before = snapshot(&saves);
        for bad in [
            saves.clone(),
            saves.join("backups"),
            saves.join("0009/../backups"),
            data.join("7952987A/./saves/x"),
            PathBuf::from(saves.to_string_lossy().to_uppercase()),
            data.clone(),
        ] {
            let r = backup_before_play(&data, &bad, 10, "2026-12-20_12-00-00");
            assert!(r.is_err(), "{} must be rejected", bad.display());
        }
        assert_eq!(snapshot(&saves), before);
        assert!(!saves.join("backups").exists() && !saves.join("launcher-2026-12-20_12-00-00").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn no_saves_yet_starts_without_a_backup() {
        let base = scratch("nosaves");
        let r = backup_before_play(&base.join("save"), &base.join("save-backups"), 10, "2026-12-20_12-00-00").unwrap();
        assert_eq!(r, PreBackup::NoSaves(saves_dir(&base.join("save"))));
        assert!(!base.join("save-backups").exists() && !base.join("save").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn logs_are_split_and_only_the_newest_stamped_ones_stay() {
        let logs = scratch("logs");
        for d in 1..=11 {
            for kind in ["play", "out"] {
                std::fs::write(logs.join(format!("2026-12-{d:02}_10-00-00-{kind}.log")), b"").unwrap();
            }
        }
        std::fs::write(logs.join("notes.txt"), b"").unwrap();
        assert_eq!(prune_logs(&logs, 20).unwrap(), 2);
        assert!(!logs.join("2026-12-01_10-00-00-play.log").exists());
        assert!(!logs.join("2026-12-01_10-00-00-out.log").exists());
        assert!(logs.join("2026-12-02_10-00-00-out.log").exists() && logs.join("notes.txt").exists());
        let (p, o) = log_names(&logs, "2026-12-20_12-00-00");
        assert_eq!(p.file_name().unwrap(), "2026-12-20_12-00-00-play.log");
        assert_eq!(o.file_name().unwrap(), "2026-12-20_12-00-00-out.log");
        assert!(has_stamp(&stamp_now()));
        std::fs::remove_dir_all(&logs).ok();
    }

    #[test]
    fn the_command_line_and_env_block_are_what_start_process_builds() {
        let args: Vec<String> = ["run", r"D:\Games\Title\game_scarlett_master.exe", "--console", "series-x", "--execute"]
            .map(String::from)
            .into();
        assert_eq!(
            command_line(Path::new(r"D:\Games\Larp\play\bin\larp.exe"), &args),
            r#""D:\Games\Larp\play\bin\larp.exe" run D:\Games\Title\game_scarlett_master.exe --console series-x --execute"#
        );
        assert_eq!(quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(""), r#""""#);
        let block = env_block(&[("b".into(), "2".into()), ("A".into(), "1".into())]);
        assert_eq!(String::from_utf16(&block).unwrap(), "A=1\0b=2\0\0");
    }

    #[test]
    fn the_manual_backup_refuses_a_target_inside_its_source() {
        let base = scratch("manual");
        assert!(is_within(&base.join("data/backups/x"), &base.join("data")));
        assert!(!is_within(&base.join("backups"), &base.join("data")));
        assert!(!is_within(&base.join("database"), &base.join("data")));
        std::fs::remove_dir_all(&base).ok();
    }
}
