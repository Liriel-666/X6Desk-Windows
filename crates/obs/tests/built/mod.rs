//! The plugin's library this test was built with (`libx5desk_obs.so` on Linux, `.dylib` on macOS), for
//! tests/symbols.rs (macOS) and tests/e2e.rs.
use std::{
    env::consts::{DLL_PREFIX, DLL_SUFFIX},
    path::PathBuf,
};

/// The cdylib beside the test binary (`target/debug/deps`), or with cargo's build-dir layout
/// (`target/debug/build/obs/<hash>/out`, cargo 1.100) in a sibling hash's dir; the newest if there are several.
pub fn dylib() -> PathBuf {
    let name = format!("{DLL_PREFIX}x5desk_obs{DLL_SUFFIX}");
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap();
    let mut c = vec![dir.join(&name)];
    if let Some(Ok(d)) = dir.parent().and_then(|p| p.parent()).map(std::fs::read_dir) {
        c.extend(d.flatten().map(|e| e.path().join("out").join(&name)));
    }
    let t = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
    c.into_iter()
        .filter(|p| p.is_file())
        .max_by_key(t)
        .unwrap_or_else(|| panic!("no {name} near {}", dir.display()))
}
