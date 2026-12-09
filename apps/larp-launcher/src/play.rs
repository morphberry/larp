//! Play: the old PowerShell play script's steps, shared by the window's Play button and `--play`.

use std::path::PathBuf;

use crate::config::Config;
use crate::{options, system, tools};

/// What Play starts: the exe, its folders, the arguments and the LARP_* environment.
pub struct LaunchPlan {
    pub exe: PathBuf,
    pub game: Option<PathBuf>,
    pub root: PathBuf,
    pub work_dir: PathBuf,
    pub logs: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl LaunchPlan {
    pub fn of(cfg: &Config) -> LaunchPlan {
        let exe = system::larp_exe(&cfg.launcher.larp_exe);
        let root = system::larp_root(&exe);
        let game = system::game_dir(&cfg.launcher.game_dir, &root).map(|d| d.join(system::GAME_EXE));
        let work_dir = match exe.parent() {
            Some(dir) if cfg.launcher.start_in_exe_folder && !dir.as_os_str().is_empty() => dir.to_path_buf(),
            _ => root.clone(),
        };
        let game_arg = game.as_ref().map(|g| g.to_string_lossy().into_owned()).unwrap_or_default();
        LaunchPlan {
            args: options::args_for(&cfg.options, &game_arg),
            env: options::env_for(&cfg.options, &system::base_env(&root)),
            logs: root.join("logs"),
            exe,
            game,
            root,
            work_dir,
        }
    }

    /// LARP_DATA_DIR as larp will get it (the base env always sets one).
    pub fn data_dir(&self) -> PathBuf {
        self.env
            .iter()
            .find(|(k, _)| k == "LARP_DATA_DIR")
            .map(|(_, v)| PathBuf::from(v))
            .unwrap_or_else(|| self.root.join("data"))
    }
}

pub enum Note {
    Ok(String),
    Warn(String),
}

pub struct Started {
    pub launched: tools::Launched,
    pub notes: Vec<Note>,
}

/// Checks, backs up and starts, in the old PowerShell play script's order: refuse if larp is already running,
/// back the saves up (a failed backup means no start), then start larp as a direct child.
pub fn start(cfg: &Config) -> Result<Started, String> {
    let plan = LaunchPlan::of(cfg);
    let l = &cfg.launcher;
    if !plan.exe.is_file() {
        return Err(format!("larp.exe not found at {}. Set it under Advanced → Folders.", plan.exe.display()));
    }
    let Some(game) = plan.game.as_ref().filter(|g| g.is_file()) else {
        return Err("Game folder not set or game exe missing. Set it under Advanced → Folders.".into());
    };
    let _ = game;
    let mut notes = Vec::new();
    let name = plan.exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if l.refuse_if_running {
        let pids = tools::running(&name);
        if !pids.is_empty() {
            return Err(format!("{name} is already running (pid {pids:?}). Close it first."));
        }
    }
    if l.backup_saves_before_play {
        let backups = tools::backups_dir(&plan.root);
        match tools::backup_before_play(&plan.data_dir(), &backups, l.keep_backups, &tools::stamp_now()) {
            Ok(tools::PreBackup::Copied { dest, files, bytes, .. }) => {
                notes.push(Note::Ok(format!("Saves backed up and checked ({files} files, {bytes} bytes) to {}", dest.display())))
            }
            Ok(tools::PreBackup::NoSaves(saves)) => {
                notes.push(Note::Warn(format!("No saves at {} yet; nothing to back up.", saves.display())))
            }
            Err(e) => return Err(format!("Save backup FAILED, not starting: {e}")),
        }
    }
    let launched = tools::launch(&plan.exe, &plan.work_dir, &plan.logs, l.keep_logs, &plan.args, &plan.env)
        .map_err(|e| format!("Could not start {name}: {e}"))?;
    notes.push(Note::Ok(format!("Started. Logs: {} and {}", launched.play_log.display(), launched.out_log.display())));
    Ok(Started { launched, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Preset, apply_preset};

    /// A play folder: bin\<exe>, title\game exe, save\7952987A\saves, the toml's settings.
    fn setup(tag: &str, exe_body: &str) -> (PathBuf, Config) {
        let base = std::env::temp_dir().join(format!("larp-launcher-play-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let play = base.join("play");
        std::fs::create_dir_all(play.join("bin")).unwrap();
        std::fs::create_dir_all(base.join("title")).unwrap();
        std::fs::write(base.join("title").join(system::GAME_EXE), b"").unwrap();
        let exe = play.join("bin/larp.exe");
        std::fs::write(&exe, exe_body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let saves = tools::saves_dir(&play.join("save"));
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("0"), b"my save").unwrap();
        let mut cfg = Config::default();
        apply_preset(&mut cfg.options, Preset::Morphberry);
        cfg.launcher.larp_exe = exe.to_string_lossy().into_owned();
        cfg.launcher.game_dir = base.join("title").to_string_lossy().into_owned();
        cfg.launcher.start_in_exe_folder = true;
        cfg.options.insert("LARP_DATA_DIR".into(), play.join("save").to_string_lossy().into_owned());
        cfg.options.insert("LARP_CACHE_DIR".into(), play.join("cache").to_string_lossy().into_owned());
        (base, cfg)
    }

    #[test]
    fn a_failed_backup_blocks_play() {
        let (base, cfg) = setup("blocked", "");
        // A file where the backup folder must go.
        std::fs::write(base.join("play/save-backups"), b"x").unwrap();
        let err = start(&cfg).err().expect("must refuse");
        assert!(err.starts_with("Save backup FAILED"), "{err}");
        assert!(!base.join("play/logs").exists(), "nothing was started");
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn play_starts_larp_directly_in_its_folder_with_the_saves_env_after_a_backup() {
        // A stand-in larp.exe that records its folder, arguments and LARP_DATA_DIR.
        let (base, cfg) = setup("direct", "#!/bin/sh\necho \"$PWD|$*|$LARP_DATA_DIR|${LARP_PERF_OVERLAY:-unset}\" >&2\necho out\n");
        let started = start(&cfg).unwrap();
        let code = started.launched.game.wait().unwrap();
        assert_eq!(code, 0);
        let play = base.join("play");
        let err = std::fs::read_to_string(&started.launched.play_log).unwrap();
        let want_dir = std::fs::canonicalize(play.join("bin")).unwrap();
        let got: Vec<&str> = err.trim().split('|').collect();
        assert_eq!(std::fs::canonicalize(got[0]).unwrap(), want_dir);
        assert_eq!(got[1], format!("run {} --console series-x --execute", base.join("title").join(system::GAME_EXE).display()));
        assert_eq!(std::path::Path::new(got[2]), play.join("save"));
        assert_eq!(got[3], "unset");
        assert_eq!(std::fs::read_to_string(&started.launched.out_log).unwrap(), "out\n");
        let backups: Vec<_> = std::fs::read_dir(play.join("save-backups")).unwrap().filter_map(Result::ok).collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(backups[0].path().join("0")).unwrap(), b"my save");
        // Already running is checked by exe name on Windows; here only the backup + start.
        std::fs::remove_dir_all(&base).ok();
    }
}
