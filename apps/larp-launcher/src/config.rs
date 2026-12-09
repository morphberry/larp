//! `launcher.toml` beside the launcher exe: the current options, the saved profiles and
//! the launcher's own settings. Written after every change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::options::Values;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AfterPlay {
    #[default]
    Minimise,
    Close,
    Stay,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launcher {
    /// `larp.exe` to start; empty = beside the launcher (or `bin\larp.exe`).
    pub larp_exe: String,
    /// The unpacked game folder; empty = `game-dir.txt` in the Larp folder.
    pub game_dir: String,
    pub after_play: AfterPlay,
    /// Start larp.exe in its own folder (as the old PowerShell play script did) instead of the Larp folder.
    pub start_in_exe_folder: bool,
    /// Before every Play, copy `<data>\7952987A\saves` to `<Larp folder>\save-backups\launcher-<stamp>`
    /// (the old PowerShell play script's backup folder), check it, keep the newest `keep_backups` of the launcher's
    /// own; a failed or mismatched copy stops the start.
    pub backup_saves_before_play: bool,
    pub keep_backups: usize,
    /// Refuse to start while a process with larp.exe's file name is running.
    pub refuse_if_running: bool,
    /// Stay alive until the game exits (Steam keeps the session and Steam Input config).
    pub wait_for_game: bool,
    /// Then exit too, so Steam ends the session with the game.
    pub exit_after_game: bool,
    /// `logs\<stamp>-play.log` (stderr) + `<stamp>-out.log` (stdout); the newest this many are kept.
    pub keep_logs: usize,
    /// The profile the values were last loaded from or saved to.
    pub profile: String,
}

impl Default for Launcher {
    fn default() -> Self {
        Launcher {
            larp_exe: String::new(),
            game_dir: String::new(),
            after_play: AfterPlay::default(),
            start_in_exe_folder: false,
            backup_saves_before_play: true,
            keep_backups: 10,
            refuse_if_running: true,
            wait_for_game: true,
            exit_after_game: true,
            keep_logs: 20,
            profile: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub launcher: Launcher,
    /// The values in use (option id -> value; absent = not set).
    pub options: Values,
    /// Saved profiles (name -> values; folders are not part of a profile).
    pub profiles: BTreeMap<String, Values>,
}

impl Config {
    pub fn path() -> PathBuf {
        crate::system::launcher_dir().join("launcher.toml")
    }

    pub fn load_from(path: &Path) -> Option<Config> {
        let text = std::fs::read_to_string(path).ok()?;
        toml::from_str(&text).ok()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let header = "# LarpCity — Morphberry build launcher. Written by the launcher; safe to edit while it is closed.\n";
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, format!("{header}{text}"))?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Preset, apply_preset};

    #[test]
    fn launcher_toml_round_trips() {
        let mut c = Config::default();
        c.launcher.larp_exe = r"E:\Larp\bin\larp.exe".into();
        c.launcher.after_play = AfterPlay::Close;
        c.launcher.profile = "Mine".into();
        apply_preset(&mut c.options, Preset::Morphberry);
        c.options.insert("LARP_DLSS_PATH".into(), r"E:\Larp\bin\streamline".into());
        c.profiles.insert("Mine".into(), Preset::LowEnd.values());
        let dir = std::env::temp_dir().join(format!("larp-launcher-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("launcher.toml");
        c.save_to(&p).unwrap();
        let back = Config::load_from(&p).unwrap();
        assert_eq!(back, c);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("LARP_PIPELINE_WAIT_MS = \"8\""), "{text}");
        assert!(text.contains("after_play = \"close\""), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_or_partial_file_gives_defaults() {
        let c: Config = toml::from_str("[launcher]\ngame_dir = 'D:/g'\n").unwrap();
        assert_eq!(c.launcher.game_dir, "D:/g");
        assert_eq!(c.launcher.after_play, AfterPlay::Minimise);
        // The old play script's safety steps are on unless the file turns them off.
        let l = &c.launcher;
        assert!(l.backup_saves_before_play && l.refuse_if_running && l.wait_for_game && l.exit_after_game);
        assert_eq!((l.keep_backups, l.keep_logs), (10, 20));
        let off: Config = toml::from_str("[launcher]\nwait_for_game = false\n").unwrap();
        assert!(!off.launcher.wait_for_game && off.launcher.refuse_if_running);
        assert!(c.options.is_empty() && c.profiles.is_empty());
        assert!(Config::load_from(Path::new("/nonexistent/launcher.toml")).is_none());
    }
}
