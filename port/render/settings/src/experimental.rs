//! Compile-time switches shared by the launcher and direct game starts.
//! Keep the schema stable so moving between builds preserves private choices.
pub const REFLEX2: bool = cfg!(feature = "reflex2");
pub const DLSS: bool = cfg!(feature = "dlss");
pub const DLAA: bool = cfg!(feature = "dlaa");
pub const DLSS_NR: bool = cfg!(feature = "dlss_nr");
pub const DLSS_FG: bool = cfg!(feature = "dlss_fg");
pub const FG_COMPAT: bool = cfg!(feature = "fg_compat");
pub const NR_COMPAT: bool = cfg!(feature = "nr_compat");

/// Test a canonical environment name and value, including direct environment overrides.
pub fn allowed(env: &str, value: &str) -> bool {
    match env {
        "DHD_FRAME_WARP" => REFLEX2 || value == "0",
        "DHD_WARP_REACH" => REFLEX2,
        "DHD_DLSS" if value.eq_ignore_ascii_case("dlaa") => DLAA,
        "DHD_DLSS" => DLSS || value.eq_ignore_ascii_case("off"),
        "DHD_DLSS_NR" => DLSS_NR || value == "0",
        "DHD_DLSS_NR_SCALE" => DLSS_NR,
        "DHD_DLSS_FG" => DLSS_FG || value == "0",
        _ => true,
    }
}

#[test]
fn graphics_policy() {
    assert!(allowed("DHD_REFLEX", "boost"));
    assert!(allowed("DHD_AA", "smaa"));
    assert!(allowed("DHD_DLSS", "off"));
    assert_eq!(allowed("DHD_DLSS", "DLAA"), DLAA);
    assert_eq!(allowed("DHD_DLSS", "quality"), DLSS);
    assert_eq!(allowed("DHD_DLSS_FG", "1"), DLSS_FG);
    assert_eq!(allowed("DHD_DLSS_NR", "1"), DLSS_NR);
    assert_eq!(allowed("DHD_DLSS_NR_SCALE", "0.5"), DLSS_NR);
    assert_eq!(allowed("DHD_FRAME_WARP", "1"), REFLEX2);
    assert_eq!(allowed("DHD_WARP_REACH", "1.5"), REFLEX2);
}
