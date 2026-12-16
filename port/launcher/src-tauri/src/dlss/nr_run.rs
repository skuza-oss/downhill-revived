//! App-local community Neural Rendering. Keep all package code away from the
//! launcher and ordinary game. Each opt-in launch gets a fresh directory and
//! only the allowlisted members from the verified cache (finding 295).
use super::{nr_files, verified_copy, Place, Result, COMMUNITY_NR};
use crate::{game::GAME_EXE, log};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::Path,
    process::Child,
};
use tempfile::{Builder, TempDir};

pub struct Run {
    dir: TempDir,
    mode: String,
}

// Use the published package's own settings. Leave FG to the game's existing
// renderer and the driver, and keep runtime downloads under launcher control.
fn config(input: &str) -> Result<String> {
    let mut output = String::with_capacity(input.len());
    let mut section = "";
    let mut count = 0;
    for line in input.lines() {
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s;
        }
        let key = line.split_once('=').map_or("", |(key, _)| key);
        let value = match (section, key) {
            ("FrameGen", "External")
            | ("Inputs", "EnableDlssInputs")
            | ("DlssNr", "Enabled")
            | ("NvApi", "DisableOTA") => Some("true"),
            ("FrameGen", "Enabled")
            | ("DLSSG", "MfgUnlock" | "AmpereMfgSpoofArchToGame")
            | ("DlssNr", "UnlockGameNR")
            | ("Spoofing", "StreamlineSpoofing" | "Dxgi" | "SpoofHAGS")
            | ("Hotfix", "CheckForUpdate") => Some("false"),
            _ => None,
        };
        if let Some(value) = value {
            output.push_str(key);
            output.push('=');
            output.push_str(value);
            count += 1;
        } else {
            output.push_str(line);
        }
        output.push_str("\r\n");
    }
    if count != 12 {
        return Err("unexpected Neural Rendering configuration".into());
    }
    Ok(output)
}

fn verified_game_copy(src: &Path, dest: &Path) -> Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(src)?, &mut hash)?;
    let pin = format!("{:x}", hash.finalize());
    fs::copy(src, dest)?;
    verified_copy(File::open(dest)?, io::sink(), fs::metadata(src)?.len(), &pin, |_| {})
}

impl Run {
    pub(super) fn stage(place: &Place, ini: &dhd_settings::Ini) -> Result<Self> {
        let cache = std::path::absolute(place.data.join(COMMUNITY_NR.dir))?;
        let dir = Builder::new().prefix("run-").tempdir_in(cache.parent().unwrap())?;
        for &(name, pin) in nr_files::FILES {
            if name.starts_with("Licenses/") {
                continue;
            }
            let source = cache.join(name);
            let dest = dir.path().join(name);
            fs::create_dir_all(dest.parent().unwrap())?;
            if name == "OptiScaler.ini" {
                let text = fs::read_to_string(source)?;
                if format!("{:x}", Sha256::digest(text.as_bytes())) != pin {
                    return Err("unexpected Neural Rendering settings".into());
                }
                fs::write(dest, config(&text)?)?;
            } else if name.ends_with(".ini") || fs::hard_link(&source, &dest).is_err() {
                // Mutable settings must not affect the verified cache. FAT and some
                // portable media also need a copy instead of a same-volume link.
                verified_copy(File::open(source)?, File::create(dest)?, super::MAX_DLL, pin, |_| {})?;
            }
        }
        for name in [GAME_EXE, "dxcompiler.dll"] {
            verified_game_copy(&place.game.join(name), &dir.path().join(name))?;
        }
        let mode = ini.effective("dlss", |n| std::env::var(n).ok());
        let mode = if mode.eq_ignore_ascii_case("off") {
            "dlaa".to_owned()
        } else {
            mode
        };
        Ok(Self { dir, mode })
    }

    pub fn start(run: Option<&Self>, place: &Place) -> io::Result<Child> {
        if let Some(run) = run {
            let data = std::path::absolute(&place.data)?;
            let mut cmd = place.command(&run.dir.path().join(GAME_EXE));
            cmd.env("DHD_SETTINGS", std::path::absolute(place.settings())?)
                .env("DHD_DATA_DIR", &data)
                .env("DHD_DLSS_NR", "0")
                .env("DHD_DLSS", &run.mode);
            if std::env::var_os("DHD_MEMCARD_DIR").is_none() {
                cmd.env("DHD_MEMCARD_DIR", data.join("saves"));
            }
            match cmd.spawn() {
                Ok(child) => {
                    log::line(&place.data, "Neural Rendering: started isolated ShyVortex NR-v0.10.11");
                    return Ok(child);
                }
                Err(e) => log::line(
                    &place.data,
                    &format!("Neural Rendering launch failed, starting normally: {e}"),
                ),
            }
        }
        place.start()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Retain the last diagnostic log outside the disposable game directory.
        let log = self.dir.path().join("OptiScaler.log");
        if log.is_file() {
            let _ = fs::rename(&log, self.dir.path().parent().unwrap().join("OptiScaler.log"));
        }
    }
}
