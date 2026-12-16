//! Windows only. Play verifies requested release files before reusing them (finding 295).
//! Only the named, pinned DLLs reach the renderer's search folders.
use crate::{game::Place, log};
use dhd_settings::{DLSS_DLL, DLSS_NR_DLL, DLSS_NR_SHA256, DLSS_SHA256, STREAMLINE_DIR, STREAMLINE_DLLS};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::Path,
    time::Duration,
};
use tempfile::NamedTempFile;
use zip::ZipArchive;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Progress<'a> = dyn FnMut(&'static str, u64, u64) + 'a;

struct Package<'a> {
    label: &'static str,
    url: &'static str,
    size: u64,
    sha256: &'a str,
    dir: &'static str,
    /// Empty for a single bare DLL, otherwise the exact folder in the pinned ZIP.
    prefix: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const SR: Package<'static> = Package {
    label: "row.dlss",
    url: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlss.dll",
    size: 58_956_912,
    sha256: DLSS_SHA256,
    dir: "dlss",
    prefix: "",
    files: &[(DLSS_DLL, DLSS_SHA256)],
};

const NR: Package<'static> = Package {
    label: "row.nr",
    url: "https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip",
    size: 745_405_590,
    sha256: "ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4",
    dir: "dlss",
    // The NVIDIA-signed original only. Never extract the modified copy at the root.
    prefix: "OptiScaler/streamline/",
    files: &[(DLSS_NR_DLL, DLSS_NR_SHA256)],
};

const FG: Package<'static> = Package {
    label: "row.fg",
    url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
    size: 276_016_170,
    sha256: "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b",
    dir: STREAMLINE_DIR,
    prefix: "bin/x64/",
    files: STREAMLINE_DLLS,
};

const MAX_DLL: u64 = 276_162_560;

/// Hash while copying. Cache hits write to a sink. Large archives never live in memory.
fn verified_copy(
    mut source: impl Read,
    mut dest: impl Write,
    limit: u64,
    expected: &str,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut buffer = [0u8; 64 * 1024];
    let mut hash = Sha256::new();
    let mut done = 0;
    let mut last = 0;
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > limit {
            return Err("runtime exceeds size limit".into());
        }
        hash.update(&buffer[..n]);
        dest.write_all(&buffer[..n])?;
        if done - last >= 1024 * 1024 || done == limit {
            last = done;
            progress(done);
        }
    }
    if format!("{:x}", hash.finalize()) != expected {
        return Err("runtime SHA-256 mismatch".into());
    }
    Ok(())
}

fn cached(path: &Path, pin: &str) -> bool {
    File::open(path).is_ok_and(|file| verified_copy(file, io::sink(), MAX_DLL, pin, |_| {}).is_ok())
}

impl Package<'_> {
    fn install(&self, data: &Path, progress: &mut Progress) -> Result<()> {
        let dir = data.join(self.dir);
        if self.files.iter().all(|&(name, pin)| cached(&dir.join(name), pin)) {
            return Ok(());
        }
        fs::create_dir_all(&dir)?;
        progress(self.label, 0, self.size);
        let response = ureq::AgentBuilder::new()
            .https_only(true)
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .timeout(Duration::from_secs(900))
            .user_agent(concat!("DownhillRevived-launcher/", env!("DHD_VERSION")))
            .build()
            .get(self.url)
            .call()?;
        self.unpack(&dir, response.into_reader(), progress)
    }

    fn unpack(&self, dir: &Path, source: impl Read, progress: &mut Progress) -> Result<()> {
        let mut download = NamedTempFile::new_in(dir)?;
        verified_copy(source, &mut download, self.size, self.sha256, |n| {
            progress(self.label, n, self.size);
        })?;
        if self.prefix.is_empty() {
            download.persist(dir.join(self.files[0].0))?;
            return Ok(());
        }
        download.rewind()?;
        let mut zip = ZipArchive::new(download)?;
        let mut staged = Vec::new();
        for &(name, pin) in self.files {
            let entry = zip.by_name(&format!("{}{name}", self.prefix))?;
            let mut tmp = NamedTempFile::new_in(dir)?;
            verified_copy(entry, &mut tmp, MAX_DLL, pin, |_| {})?;
            staged.push((tmp, dir.join(name)));
        }
        // Validate the entire selected set before replacing any existing file.
        for (tmp, dest) in staged {
            tmp.persist(dest)?;
        }
        Ok(())
    }
}

fn requested(ini: &dhd_settings::Ini, env: impl Fn(&str) -> Option<String>) -> Vec<&'static Package<'static>> {
    let get = |key| ini.effective(key, &env).to_ascii_lowercase();
    if get("graphics_api") != "dx12" || get("renderer") != "native" {
        return Vec::new();
    }
    let nr = get("dlss_nr") == "1";
    let fg = get("dlss_fg") == "1";
    let mode = get("dlss");
    if !nr && !fg && !matches!(mode.as_str(), "dlaa" | "quality" | "balanced" | "performance" | "ultra") {
        return Vec::new();
    }
    let mut packages = vec![&SR];
    if nr {
        packages.push(&NR);
    }
    if fg {
        packages.push(&FG);
    }
    packages
}

/// SR/DLAA is required by both enhancements. Once it is ready, either can fail independently.
pub fn prepare(place: &Place, mut progress: impl FnMut(&'static str, u64, u64)) -> Vec<&'static str> {
    let ini = dhd_settings::read(&place.settings()).unwrap_or_default();
    let mut missing = Vec::new();
    for package in requested(&ini, |n| std::env::var(n).ok()) {
        if let Err(e) = package.install(&place.data, &mut progress) {
            log::line(
                &place.data,
                &format!("{} unavailable, continuing without it: {e}", package.label),
            );
            missing.push(package.label);
            if package.label == SR.label {
                break;
            }
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[test]
    fn selection_respects_api_renderer_and_overrides() {
        let ini = dhd_settings::Ini::parse(b"dlss = balanced\ndlss_nr = 1\ndlss_fg = 1\n");
        let labels = |ini: &_, vars: &[(&str, &str)]| {
            requested(ini, |n| vars.iter().find(|v| v.0 == n).map(|v| v.1.to_owned()))
                .iter()
                .map(|p| p.label)
                .collect::<Vec<_>>()
        };
        let off = dhd_settings::Ini::default();
        assert!(labels(&off, &[]).is_empty());
        assert!(labels(&off, &[("DHD_DLSS", "invalid")]).is_empty());
        assert!(labels(&ini, &[("DHD_WGPU_BACKEND", "Vulkan")]).is_empty());
        assert!(labels(&ini, &[("DHD_RENDER", "exact")]).is_empty());
        assert_eq!(labels(&ini, &[]), ["row.dlss", "row.nr", "row.fg"]);
        assert_eq!(labels(&off, &[("DHD_DLSS_FG", "1")]), ["row.dlss", "row.fg"]);
        assert_eq!(labels(&off, &[("DHD_DLSS_NR", "1")]), ["row.dlss", "row.nr"]);
        assert_eq!(labels(&off, &[("DHD_DLSS", "DLAA")]), ["row.dlss"]);
    }

    #[test]
    fn pinned_archive_extracts_only_the_named_member_and_rejects_corruption() {
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("test.dll", "wrong"),
            ("original/test.dll", "abc"),
            ("other.dll", "unused"),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let pin = format!("{:x}", Sha256::digest(&bytes));
        let p = Package {
            prefix: "original/",
            files: &[("test.dll", ABC)],
            sha256: &pin,
            size: bytes.len() as u64,
            ..NR
        };
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let dest = dir.join("test.dll");
        fs::write(&dest, b"old").unwrap();
        let unpack = |p: &Package, b: &[u8]| p.unpack(dir, b, &mut |_, _, _| {});
        assert!(unpack(&p, &bytes[1..]).is_err());
        assert!(unpack(
            &Package {
                files: &[("test.dll", DLSS_NR_SHA256)],
                ..p
            },
            &bytes
        )
        .is_err());
        assert!(unpack(&Package { size: 1, ..p }, &bytes).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        unpack(&p, &bytes).unwrap();
        assert!(cached(&dest, ABC));
        assert!(!cached(&dest, DLSS_NR_SHA256));
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "downloads the three pinned releases (about 1 GB)"]
    fn runtime_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        for package in [&SR, &FG, &NR] {
            package.install(data, &mut |_, _, _| {}).unwrap();
            package.install(data, &mut |_, _, _| panic!("cache miss")).unwrap();
            for &(name, pin) in package.files {
                assert!(cached(&data.join(package.dir).join(name), pin));
                println!("verified {name}");
            }
        }
    }
}
