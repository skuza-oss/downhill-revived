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

// Auto is estimated once at launch. Windowed mode can specify an inner size,
// while fullscreen and borderless normally use the primary display's pixels.
fn display_height() -> Option<u32> {
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let mut info = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: a null device selects the primary monitor. The output has no driver extension.
    unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut info) }
        .as_bool()
        .then_some(info.dmPelsHeight)
        .filter(|h| *h > 0)
}

fn working_scale(request: &str, mode: &str, height: impl FnOnce() -> Option<u32>) -> String {
    if !request.eq_ignore_ascii_case("auto") {
        // An environment override can bypass INI validation. Accept only the declared values.
        return dhd_settings::find("dlss_nr_scale")
            .and_then(|s| s.canonical(request))
            .unwrap_or("1")
            .to_owned();
    }
    // Match the game's pre-SR input size (dlss/sr.rs). Avoid upscaling small inputs.
    let (n, d) = match mode.to_ascii_lowercase().as_str() {
        "quality" => (2, 3),
        "balanced" => (58, 100),
        "performance" => (1, 2),
        "ultra" => (1, 3),
        _ => (1, 1),
    };
    let output = height().filter(|h| *h > 0).unwrap_or(1080).min(8192);
    let input = (output * n + d / 2) / d;
    if input <= 720 {
        return "1".into();
    }
    format!("{:.6}", (720.0 / input as f64).max(0.25))
}

// Use the published package's own settings. Leave FG to the game's existing
// renderer and the driver, and keep runtime downloads under launcher control.
fn config(input: &str, scale: &str) -> Result<String> {
    let mut output = String::with_capacity(input.len());
    let mut section = "";
    let mut count = 0;
    for line in input.lines() {
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s;
        }
        let key = line.split_once('=').map_or("", |(key, _)| key);
        let value = match (section, key) {
            ("DlssNr", "WorkingScale") => Some(scale),
            ("DlssNr", "Passes" | "Transfer") => Some("1"),
            ("DlssNr", "RunBeforeSR" | "MatchGuides") => Some("true"),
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
    if count != 17 {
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
        let get = |key| super::filtered(ini, key, |n| std::env::var(n).ok());
        let mode = get("dlss");
        let mode = if mode.eq_ignore_ascii_case("off") {
            "dlaa".to_owned()
        } else {
            mode
        };
        let request = get("dlss_nr_scale");
        let scale = working_scale(&request, &mode, || {
            if get("window").eq_ignore_ascii_case("windowed") {
                if let Ok(h @ 1..) = get("height").parse::<u32>() {
                    return Some(h);
                }
            }
            display_height()
        });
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
                fs::write(dest, config(&text, &scale)?)?;
            } else if name.ends_with(".ini") || fs::hard_link(&source, &dest).is_err() {
                // Mutable settings must not affect the verified cache. FAT and some
                // portable media also need a copy instead of a same-volume link.
                verified_copy(File::open(source)?, File::create(dest)?, super::MAX_DLL, pin, |_| {})?;
            }
        }
        for name in [GAME_EXE, "dxcompiler.dll"] {
            verified_game_copy(&place.game.join(name), &dir.path().join(name))?;
        }
        log::line(
            &place.data,
            &format!("Neural Rendering: pre-SR WorkingScale={scale} ({request}, mode {mode})"),
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_independent_of_display_and_mode_when_explicit() {
        for value in ["1", "0.75", "0.666667", "0.5", "0.375", "0.25"] {
            assert_eq!(
                working_scale(value, "quality", || panic!("manual display query")),
                value
            );
        }
        assert_eq!(working_scale("0.5\nPasses=3", "dlaa", || None), "1");
        assert_eq!(working_scale("auto", "dlaa", || None), "0.666667");
        assert_eq!(working_scale("auto", "quality", || None), "1");
        assert_eq!(working_scale("auto", "quality", || Some(2160)), "0.500000");
        assert_eq!(working_scale("auto", "performance", || Some(1440)), "1");
        assert_eq!(working_scale("auto", "dlaa", || Some(4320)), "0.250000");
    }

    #[test]
    fn only_the_neural_section_gets_the_model_scale() {
        let sample = "[FrameGen]\nExternal=\nEnabled=\n[Inputs]\nEnableDlssInputs=\n[NvApi]\nDisableOTA=\n\
            [DLSSG]\nMfgUnlock=\nAmpereMfgSpoofArchToGame=\n[Spoofing]\nStreamlineSpoofing=\nDxgi=\nSpoofHAGS=\n\
            [Hotfix]\nCheckForUpdate=\n[Other]\nWorkingScale=auto\n[DlssNr]\nEnabled=\nUnlockGameNR=\n\
            WorkingScale=auto\nPasses=auto\nTransfer=auto\nMatchGuides=auto\nRunBeforeSR=auto\n";
        let result = config(sample, "0.666667").unwrap();
        assert!(result.contains("[Other]\r\nWorkingScale=auto\r\n"));
        assert!(
            result.contains("WorkingScale=0.666667\r\nPasses=1\r\nTransfer=1\r\nMatchGuides=true\r\nRunBeforeSR=true")
        );
        assert!(config(&sample.replace("WorkingScale", "Missing"), "1").is_err());
    }
}
