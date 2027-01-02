//! macOS: the plugin's dylib as built links the way OBS loads it. It is arm64 only, its install name is
//! `@rpath/x5desk-obs` (not the build path), it exports exactly the module functions, and every flat-namespace import
//! (`-undefined dynamic_lookup`, build.rs: resolved in OBS at load) is a symbol OBS.app's libobs exports. That last
//! check needs OBS.app (`X5_OBS_APP_DIR` names one elsewhere than /Applications) and returns with a note without it.
//! The deployment target is packaging/macos/obs-plugin.sh's check, on the release binary: this debug one has cargo's.
#![cfg(target_os = "macos")]

mod built;

use std::{collections::BTreeSet, ffi::OsStr, path::PathBuf, process::Command};

/// `cmd args`'s stdout; it must succeed.
fn out(cmd: &str, args: &[&OsStr]) -> String {
    let o = Command::new(cmd).args(args).output().expect(cmd);
    assert!(
        o.status.success(),
        "{cmd} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

/// The symbols `nm -gU` lists as defined and external, without the leading underscore.
fn exports(lib: &OsStr) -> BTreeSet<String> {
    out("nm", &["-gU".as_ref(), lib])
        .lines()
        .filter_map(|l| l.split_whitespace().last())
        .map(|s| s.strip_prefix('_').unwrap_or(s).to_string())
        .collect()
}

#[test]
fn symbols() {
    let lib = built::dylib();
    let l = lib.as_os_str();
    println!("{}", lib.display());
    assert_eq!(out("lipo", &["-archs".as_ref(), l]).trim(), "arm64");
    // otool -D: the path, then the install name
    let d = out("otool", &["-D".as_ref(), l]);
    assert_eq!(d.lines().nth(1), Some("@rpath/x5desk-obs"), "{d}");
    let module = [
        "obs_current_module",
        "obs_module_description",
        "obs_module_load",
        "obs_module_name",
        "obs_module_set_pointer",
        "obs_module_ver",
    ];
    assert_eq!(exports(l), module.map(String::from).into());
    // the binds into the flat namespace: "<flat-namespace>/_name" in the target column
    let f = out("dyld_info", &["-fixups".as_ref(), l]);
    let flat: BTreeSet<&str> = f
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("<flat-namespace>/_"))
        .collect();
    // the parse found them (two-level binds would leave this empty and the check below vacuous)
    for s in [
        "blog",
        "gs_texture_create_from_iosurface",
        "obs_register_source_s",
    ] {
        assert!(flat.contains(s), "{s} is no flat-namespace import:\n{f}");
    }
    let app =
        std::env::var_os("X5_OBS_APP_DIR").map_or("/Applications/OBS.app".into(), PathBuf::from);
    let obs = app.join("Contents/Frameworks/libobs.framework/libobs");
    if !obs.is_file() {
        println!(
            "{}: no libobs; the {} flat-namespace imports not checked",
            obs.display(),
            flat.len()
        );
        return;
    }
    let have = exports(obs.as_os_str());
    let missing: Vec<_> = flat.iter().filter(|s| !have.contains(**s)).collect();
    assert!(missing.is_empty(), "not in {}: {missing:?}", obs.display());
    println!(
        "{} flat-namespace imports, all in {}",
        flat.len(),
        obs.display()
    );
}
