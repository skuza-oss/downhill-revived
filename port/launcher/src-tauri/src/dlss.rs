//! Windows only. Play verifies requested release files before reusing them (finding 295).
//! Only the named, pinned DLLs reach the renderer's search folders.
mod nr_files;
mod nr_run;
use crate::{game::Place, log};
use dhd_settings::experimental as flags;
use dhd_settings::{
    DLSS_DLL, DLSS_NR_DLL, DLSS_NR_SHA256, DLSS_SHA256, SM86_DIR, SM86_DLLS, STREAMLINE_DIR, STREAMLINE_DLLS,
};
pub use nr_run::Run;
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

const COMMUNITY_NR: Package<'static> = Package {
    label: "row.nr.community",
    dir: "dlss-nr/NR-v0.10.11/cache",
    prefix: "",
    files: nr_files::FILES,
    ..NR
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

// The upstream archive also contains alternate SR and RR implementations. Only the
// five files in the shared FG manifest are installed, inside a private directory.
const SM86: Package<'static> = Package {
    label: "row.fg.community",
    url:
        "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
    size: 145_644_848,
    sha256: "032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860",
    dir: SM86_DIR,
    prefix: "",
    files: SM86_DLLS,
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
        if self.prefix.is_empty() && self.files.len() == 1 {
            download.persist(dir.join(self.files[0].0))?;
            return Ok(());
        }
        download.rewind()?;
        let mut zip = ZipArchive::new(download)?;
        let mut staged = Vec::new();
        for &(name, pin) in self.files {
            // Keep the community runtime dormant until the game explicitly loads it.
            let member = if name == "dlssg_sm86.dll" { "version.dll" } else { name };
            let entry = zip.by_name(&format!("{}{member}", self.prefix))?;
            let mut tmp = NamedTempFile::new_in(dir)?;
            verified_copy(entry, &mut tmp, MAX_DLL, pin, |_| {})?;
            staged.push((tmp, dir.join(name)));
        }
        // Validate the entire selected set before replacing any existing file.
        for (tmp, dest) in staged {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            tmp.persist(dest)?;
        }
        Ok(())
    }
}

// An integrated GPU next to an RTX laptop GPU is normal. If multiple NVIDIA
// boards disagree, leave the optional community package out of automatic setup.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Adapter {
    Standard,
    Rtx20Or30,
    Rtx40,
}

fn classify(name: &str) -> Adapter {
    if dhd_settings::legacy_rtx(name) {
        return Adapter::Rtx20Or30;
    }
    let mut words = name.split_ascii_whitespace();
    if words.any(|word| word.eq_ignore_ascii_case("rtx")) {
        let model = words.next().unwrap_or_default().to_ascii_lowercase();
        let digits = model.trim_end_matches("super").trim_end_matches("ti");
        if matches!(digits, "4050" | "4060" | "4070" | "4080" | "4090") {
            return Adapter::Rtx40;
        }
    }
    Adapter::Standard
}

fn adapter_kind() -> Adapter {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ERROR_NOT_FOUND};
    // SAFETY: DXGI owns the returned COM interfaces. GetDesc1 fills a fixed array.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Adapter::Standard;
        };
        let mut kind = None;
        for index in 0.. {
            let adapter = match factory.EnumAdapters1(index) {
                Ok(adapter) => adapter,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return kind.unwrap_or(Adapter::Standard),
                Err(_) => return Adapter::Standard,
            };
            let Ok(desc) = adapter.GetDesc1() else {
                return Adapter::Standard;
            };
            if desc.VendorId == 0x10de {
                let name = String::from_utf16_lossy(&desc.Description);
                let current = classify(name.trim_end_matches('\0'));
                if kind.is_some_and(|k| k != current) {
                    return Adapter::Standard;
                }
                kind = Some(current);
            }
        }
        Adapter::Standard
    }
}

pub fn supports_nr_scale() -> bool {
    adapter_kind() != Adapter::Standard
}

pub(super) fn filtered(ini: &dhd_settings::Ini, key: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let value = ini.effective(key, env);
    let setting = dhd_settings::find(key).expect("known graphics setting");
    if flags::allowed(setting.env, &value) { value } else { setting.default.to_owned() }
}

fn requested(
    ini: &dhd_settings::Ini,
    env: impl Fn(&str) -> Option<String>,
    adapter: impl FnOnce() -> Adapter,
) -> Vec<&'static Package<'static>> {
    let get = |key| filtered(ini, key, &env).to_ascii_lowercase();
    if get("graphics_api") != "dx12" || get("renderer") != "native" {
        return Vec::new();
    }
    let nr = get("dlss_nr") == "1";
    let fg = get("dlss_fg") == "1";
    let mode = get("dlss");
    if !nr && !fg && !matches!(mode.as_str(), "dlaa" | "quality" | "balanced" | "performance" | "ultra") {
        return Vec::new();
    }
    let kind = if nr || fg { adapter() } else { Adapter::Standard };
    let mut packages = vec![&SR];
    if nr {
        packages.push(if !flags::NR_COMPAT || kind == Adapter::Standard { &NR } else { &COMMUNITY_NR });
    }
    if fg {
        packages.push(&FG);
        if flags::FG_COMPAT && kind == Adapter::Rtx20Or30 {
            packages.push(&SM86);
        }
    }
    packages
}

/// SR/DLAA is required by both enhancements. Once it is ready, either can fail independently.
pub fn prepare(place: &Place, mut progress: impl FnMut(&'static str, u64, u64)) -> (Vec<&'static str>, Option<Run>) {
    if !flags::DLSS && !flags::DLAA {
        return (Vec::new(), None);
    }
    let ini = dhd_settings::read(&place.settings()).unwrap_or_default();
    let mut missing = Vec::new();
    let mut run = None;
    for package in requested(&ini, |n| std::env::var(n).ok(), adapter_kind) {
        let result = package.install(&place.data, &mut progress).and_then(|()| {
            if package.dir == COMMUNITY_NR.dir {
                run = Some(Run::stage(place, &ini)?);
            }
            Ok(())
        });
        if let Err(e) = result {
            log::line(
                &place.data,
                &format!("{} unavailable, continuing without it: {e}", package.label),
            );
            missing.push(package.label);
            if package.label == SR.label || package.label == FG.label {
                break;
            }
        }
    }
    (missing, run)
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
            requested(
                ini,
                |n| vars.iter().find(|v| v.0 == n).map(|v| v.1.to_owned()),
                || Adapter::Standard,
            )
            .iter()
            .map(|p| p.label)
            .collect::<Vec<_>>()
        };
        let off = dhd_settings::Ini::default();
        assert!(labels(&off, &[]).is_empty());
        assert!(labels(&off, &[("DHD_DLSS", "invalid")]).is_empty());
        assert!(labels(&ini, &[("DHD_WGPU_BACKEND", "Vulkan")]).is_empty());
        assert!(labels(&ini, &[("DHD_RENDER", "exact")]).is_empty());
        let mut expected = Vec::new();
        if flags::DLSS || flags::DLSS_NR || flags::DLSS_FG { expected.push("row.dlss"); }
        if flags::DLSS_NR { expected.push("row.nr"); }
        if flags::DLSS_FG { expected.push("row.fg"); }
        assert_eq!(labels(&ini, &[]), expected);
        assert_eq!(labels(&off, &[("DHD_DLSS_FG", "1")]), if flags::DLSS_FG { vec!["row.dlss", "row.fg"] } else { vec![] });
        assert_eq!(labels(&off, &[("DHD_DLSS_NR", "1")]), if flags::DLSS_NR { vec!["row.dlss", "row.nr"] } else { vec![] });
        assert_eq!(labels(&off, &[("DHD_DLSS", "DLAA")]), if flags::DLAA { vec!["row.dlss"] } else { vec![] });
    }

    #[test]
    fn community_nr_is_limited_to_known_cards_and_the_nr_switch() {
        assert_eq!(classify("NVIDIA GeForce RTX 4090 Laptop GPU"), Adapter::Rtx40);
        assert_eq!(classify("NVIDIA GeForce RTX 4070Ti SUPER"), Adapter::Rtx40);
        for name in ["RTX 4000 Ada", "RTX 5090", "RTX A4000"] {
            assert_eq!(classify(name), Adapter::Standard);
        }
        let ini = dhd_settings::Ini::parse(b"dlss_nr=1\ndlss_fg=1\n");
        let paths = |kind| {
            requested(&ini, |_| None, || kind)
                .into_iter()
                .map(|p| p.dir)
                .collect::<Vec<_>>()
        };
        for kind in [Adapter::Rtx40, Adapter::Rtx20Or30, Adapter::Standard] {
            let files = paths(kind);
            assert_eq!(files.contains(&COMMUNITY_NR.dir), flags::NR_COMPAT && kind != Adapter::Standard);
            assert_eq!(files.contains(&SM86_DIR), flags::FG_COMPAT && kind == Adapter::Rtx20Or30);
            assert_eq!(files.contains(&STREAMLINE_DIR), flags::DLSS_FG);
        }
        let off = dhd_settings::Ini::parse(b"dlss=quality\n");
        assert_eq!(requested(&off, |_| None, || panic!("unexpected probe")).len(), usize::from(flags::DLSS));
    }

    #[test]
    fn community_fg_requires_enabled_fg_and_known_consumer_hardware() {
        for model in ["NVIDIA GeForce RTX 3070", "RTX 2060 SUPER", "rtx 3080ti Laptop GPU"] {
            assert!(dhd_settings::legacy_rtx(model));
        }
        for model in [
            "RTX A3000",
            "RTX 3000 Ada",
            "RTX 4070",
            "RTX 5070",
            "GTX 1660",
            "RTX 30700",
        ] {
            assert!(!dhd_settings::legacy_rtx(model));
        }
        let off = dhd_settings::Ini::default();
        assert!(requested(&off, |_| None, || panic!("unexpected DXGI probe")).is_empty());
        let on = dhd_settings::Ini::parse(b"dlss_fg = 1\n");
        let packages = requested(&on, |_| None, || Adapter::Rtx20Or30);
        assert_eq!(packages.iter().any(|p| p.dir == SM86_DIR), flags::FG_COMPAT);
        assert_eq!(packages.is_empty(), !flags::DLSS_FG);
    }

    #[test]
    #[ignore = "downloads the pinned community FG archive on an RTX 20 or 30 test machine"]
    fn community_roundtrip() {
        assert_eq!(adapter_kind(), Adapter::Rtx20Or30);
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        SM86.install(data, &mut |_, _, _| {}).unwrap();
        SM86.install(data, &mut |_, _, _| panic!("cache miss")).unwrap();
        let dir = data.join(SM86_DIR);
        assert!(!dir.join("version.dll").exists());
        assert!(!dir.join("dlssg_sm86/sr").exists());
        for &(name, pin) in SM86_DLLS {
            assert!(cached(&dir.join(name), pin));
        }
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
