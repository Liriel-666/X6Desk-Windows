//! Test helpers. Footage comes from `X5_SAMPLES`; generated fixtures go to `X5_FIXTURES` (default: `out()/fixtures`).

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// The sample directory, or None (with a note) when `X5_SAMPLES` is unset.
pub fn samples() -> Option<PathBuf> {
    let d = std::env::var_os("X5_SAMPLES").map(PathBuf::from);
    if d.is_none() {
        eprintln!("X5_SAMPLES not set: skipping");
    }
    d
}

/// Large test outputs: `out/` next to the build (`<target dir>/out`), on disk rather than in the temp dir.
pub fn out() -> PathBuf {
    let e = std::env::current_exe().unwrap();
    let d = e.ancestors().nth(3).unwrap().join("out");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Generated fixtures: `X5_FIXTURES`, else `out()/fixtures` (on disk: some are tens of MB).
pub fn fixtures() -> PathBuf {
    let d = std::env::var_os("X5_FIXTURES").map_or_else(|| out().join("fixtures"), PathBuf::from);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs a test tool (ffprobe / ffmpeg) and returns stdout; panics with stderr on failure.
pub fn tool(cmd: &str, args: &[&str]) -> String {
    let o = Command::new(cmd)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{cmd}: {e}"));
    assert!(
        o.status.success(),
        "{cmd} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

/// Whether the ffmpeg CLI has encoder `name` (Homebrew's has no libvorbis), with a note when it has not.
pub fn encoder(name: &str) -> bool {
    let has = tool("ffmpeg", &["-hide_banner", "-encoders"])
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(name));
    if !has {
        eprintln!("ffmpeg has no {name}: skipping its cases");
    }
    has
}

pub type Pkt = (i64, i64, u32, u32, u64, bool);

/// ffprobe's packets per stream: (pts, dts, duration, size, pos, key).
pub fn probe(path: &str) -> Vec<Vec<Pkt>> {
    let out = tool(
        "ffprobe",
        &[
            "-v",
            "error",
            "-show_entries",
            "packet=stream_index,pts,dts,duration,size,pos,flags",
            "-of",
            "csv=p=0",
            path,
        ],
    );
    let mut v: Vec<Vec<_>> = vec![];
    for l in out.lines() {
        let f: Vec<_> = l.split(',').collect();
        let i: usize = f[0].parse().unwrap();
        v.resize_with(v.len().max(i + 1), Vec::new);
        let n = |k: usize| f[k].parse::<i64>().unwrap();
        v[i].push((
            n(1),
            n(2),
            n(3) as u32,
            n(4) as u32,
            n(5) as u64,
            f[6].contains('K'),
        ));
    }
    v
}

/// An M4A at `p` from the workspace's AAC encoder and muxer (pts from 0), 48 kHz AAC-LC, 2 s: one channel (300 Hz),
/// two (500 and 700 Hz), or four: configuration 4, the X5's 360° audio, of the element decoder's tests' joined
/// elements (`aacsplit`); 0: configuration 0 (a PCE's), which the decoder refuses from the ASC, over packets that are
/// no audio. Its ASC.
pub fn m4a(p: &Path, ch: u16) -> Vec<u8> {
    use crate::{
        aacsplit::tests::{CONFIGS, asc, join, part, parts},
        mp4::Codec,
        mux::Mux,
    };
    let (asc, aus) = match ch {
        1 | 2 => {
            let x = part(
                &[&[300.0][..], &[500.0, 700.0]][ch as usize - 1],
                64000 * ch as u32,
                false,
                false,
            );
            (x.asc.to_vec(), x.aus)
        }
        0 => (asc(0).to_vec(), vec![vec![0x5a; 16]; 94]),
        _ => (asc(4).to_vec(), join(&parts(), CONFIGS[1].1)),
    };
    let mut x = Mux::create(p).unwrap();
    let codec = Codec::Aac {
        asc: asc.clone(),
        rate: 48000,
        ch,
    };
    let t = x.track(codec, 48000, 0, 0, false).unwrap();
    for (k, a) in aus.iter().enumerate() {
        let k = k as i64 * 1024;
        x.write(t, a, k, k, 1024, true).unwrap();
    }
    x.finish(false).unwrap();
    asc
}
