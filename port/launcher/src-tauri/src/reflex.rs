//! Optional RTX runtime. Only an explicit Frame Warp opt-in contacts the release host.
use crate::{effective, game::Place};
use dhd_settings::{WARP_DLL, WARP_SHA256};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const URL: &str = "https://github.com/skuza-oss/vodka-runtimes/releases/download/latewarp-310.7/nvngx_latewarp.dll";
const SIZE: u64 = 931952;

fn verified(bytes: &[u8]) -> bool {
    bytes.len() as u64 == SIZE && format!("{:x}", Sha256::digest(bytes)) == WARP_SHA256
}

fn install(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if fs::metadata(path).is_ok_and(|m| m.len() == SIZE)
        && fs::read(path).is_ok_and(|b| verified(&b))
    {
        return Ok(());
    }
    let mut data = Vec::new();
    ureq::get(URL)
        .timeout(Duration::from_secs(12))
        .call()?
        .into_reader()
        .take(SIZE + 1)
        .read_to_end(&mut data)?;
    if !verified(&data) {
        return Err("NVIDIA Frame Warp download failed verification".into());
    }
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.part", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

pub fn prepare(place: &Place) -> bool {
    if dhd_settings::experimental::REFLEX2 && effective(place, "frame_warp") == "1" && effective(place, "graphics_api") != "vulkan"
        && effective(place, "renderer") == "native" {
        if let Err(e) = install(&place.data.join(WARP_DLL)) {
            eprintln!("Frame Warp unavailable, starting without it: {e}");
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_corrupt_runtime() {
        assert!(!verified(&[]));
        assert!(!verified(&vec![0; SIZE as usize]));
    }

    #[test]
    #[ignore = "downloads the pinned release into a temporary directory"]
    fn runtime_roundtrip() {
        let dir = std::env::temp_dir().join(format!("dhd-warp-{}", std::process::id()));
        let path = dir.join(WARP_DLL);
        install(&path).unwrap();
        assert!(verified(&fs::read(&path).unwrap()));
        let stamp = fs::metadata(&path).unwrap().modified().unwrap();
        install(&path).unwrap();
        assert_eq!(stamp, fs::metadata(&path).unwrap().modified().unwrap());
        fs::remove_file(path).unwrap();
    }
}
