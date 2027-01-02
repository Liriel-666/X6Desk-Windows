//! A timeline clip's audio in the mixdown (`Voice`) from tracks of the workspace's AAC encoder (`X5_FIXTURES`,
//! default: the system temp dir), without lenses: only its AAC track is read.

use super::*;
use media::synth::m4a;

fn fixtures() -> PathBuf {
    std::env::var_os("X5_FIXTURES").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// A timeline of `p` from 0.5 to 1.5 s at 1×, and a plan whose one clip is `p` opened: its AAC track, no lenses.
fn plan(p: &Path) -> (edit::Timeline, Plan) {
    let mut tl = edit::Timeline::new(edit::Rate {
        num: 30000,
        den: 1001,
    });
    tl.files.push(edit::File {
        path: p.to_string_lossy().into(),
        dur: 2.0,
    });
    tl.clips.push(edit::Clip::new(0, 0.5, 1.5));
    tl.fix();
    tl.check().unwrap();
    let c = Clip {
        mp4: vec![Mp4::open(p).unwrap()],
        lens: [(0, 0); 2],
        times: vec![],
        fps: synth::FPS,
        meta: insv::Meta::default(),
        cal: Calib::parse(synth::CAL).unwrap(),
        aac: Some((0, 0)),
        poses: None,
    };
    let p = Plan {
        clips: vec![c],
        runs: vec![],
        spans: vec![],
        fps: synth::FPS,
        of: vec![0],
    };
    (tl, p)
}

/// A clip's audio is heard on two channels (`Aac::stereo`): a mono track on both sides (left and right equal, bit for
/// bit), a stereo one as it is, 360° audio as its omni channel W, the first of its four, on both sides at the X5's
/// gain (equal bit for bit too). Through the stretch at 1× (no fades here: the mixer adds them) each side follows its
/// decoded channel (over 100 dB SNR; one side alone, a swap or a gain would not).
#[test]
fn voice_on_two() {
    for f in [
        &[300.0][..],
        &[500.0, 700.0],
        &[500.0, 700.0, 900.0, 1100.0],
    ] {
        let c = f.len();
        let p = fixtures().join(format!("x5desk-voice-{c}-{}.m4a", std::process::id()));
        let asc = m4a(&p, f);
        let (tl, pl) = plan(&p);
        let mut v = Voice::new(&tl, &pl, 0, None, None).unwrap();
        v.fill(&tl, &pl, u64::MAX).unwrap();
        let (m, mut a, mut b, mut planes) = (
            Mp4::open(&p).unwrap(),
            Aac::new(&asc).unwrap(),
            vec![],
            vec![],
        );
        std::fs::remove_file(&p).unwrap();
        for s in &m.tracks[0].samples {
            m.read(s, &mut b).unwrap();
            planes.extend_from_slice(a.decode(&b).unwrap());
        }
        // output frame i plays source frame a0 + i; the stretch's first and last frames left out
        let (a0, y) = ((tl.content(0, 0.0) * R).round() as usize, &v.y);
        let n = y.len() / 2;
        let snr = |side: usize| {
            let (mut s, mut e) = (0f64, 0f64);
            for i in 1024..n - 1024 {
                let r = match c {
                    4 => foa::X5.w * planes[(a0 + i) * 4],
                    _ => planes[(a0 + i) * c + side.min(c - 1)],
                } as f64;
                (s, e) = (s + r * r, e + (y[2 * i + side] as f64 - r).powi(2));
            }
            10.0 * (s / e.max(1e-300)).log10()
        };
        let (l, r) = (snr(0), snr(1));
        let same = y.chunks_exact(2).all(|x| x[0].to_bits() == x[1].to_bits());
        println!("{c} channel(s): {n} frames, SNR {l:.1} / {r:.1} dB, left = right: {same}");
        // 30 frames at 29.97 fps
        assert_eq!(
            n as u64,
            (tl.out.fps.t(tl.frames(0).end) * R).round() as u64
        );
        assert_eq!(same, c != 2);
        assert!(l > 100.0 && r > 100.0, "{c} channel(s): {l} / {r} dB");
    }
}

/// A track the decoder refuses (a layout in a PCE) fails its clip's voice with `Aac::new`'s text.
#[test]
fn voice_refuses_pce() {
    let p = fixtures().join(format!("x5desk-voice-pce-{}.m4a", std::process::id()));
    let asc = m4a(&p, &[]);
    let (tl, pl) = plan(&p);
    std::fs::remove_file(&p).unwrap();
    let e = Voice::new(&tl, &pl, 0, None, None).err().unwrap();
    println!("a PCE: {e}");
    assert_eq!(e, format!("clip 0: AAC: {}", Aac::new(&asc).err().unwrap()));
}

/// A plain cut copies a mono or stereo track, and one in a layout the decoder refuses or at another rate than the
/// mixer's 48 kHz (a mix of it would fail); 360° audio is mixed: a job of segments, which copies only, fails on it with
/// a line that says so.
#[test]
fn copies() {
    for (f, want) in [
        (&[300.0][..], true),
        (&[500.0, 700.0], true),
        (&[500.0, 700.0, 900.0, 1100.0], false),
        (&[], true),
    ] {
        let c = f.len();
        let p = fixtures().join(format!("x5desk-copies-{c}-{}.m4a", std::process::id()));
        m4a(&p, f);
        let (tl, mut pl) = plan(&p);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(copied(&pl.clips[0].mp4[0].tracks[0]), want, "{c} channels");
        pl.spans = vec![(0, 0.5, 30)];
        let a = audio(&pl, 1001.0 / 30000.0).map(|a| a.is_some());
        println!("{c} channel(s): {a:?}");
        match want {
            true => assert_eq!(a, Ok(true), "{c} channels"),
            false => assert!(a.unwrap_err().contains("mixed, not copied")),
        }
        if let (4, mp4::Codec::Aac { asc, .. }) = (c, &mut pl.clips[0].mp4[0].tracks[0].codec) {
            *asc = vec![0x12, 0x20]; // configuration 4 at 44.1 kHz
            assert!(copied(&pl.clips[0].mp4[0].tracks[0]), "44.1 kHz");
            assert!(Voice::new(&tl, &pl, 0, None, None).is_err());
        }
    }
}
