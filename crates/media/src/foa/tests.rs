use super::*;
use crate::{
    aacsplit::{
        self,
        tests::{CONFIGS, asc, join, part, parts, quad},
    },
    audio::Aac,
    mp4::{Codec, Mp4, Track},
    music,
    mux::Mux,
    tests::{fixtures, samples},
};
use std::{io, path::Path, process::Command};

/// A whole `SA3D` box: header, then the fields of version 0 (design, Appendix B).
fn sa3d(version: u8, kind: u8, order: u32, ordering: u8, norm: u8, map: &[u32]) -> Vec<u8> {
    let mut b = vec![version, kind];
    b.extend(order.to_be_bytes());
    b.extend([ordering, norm]);
    b.extend((map.len() as u32).to_be_bytes());
    b.extend(map.iter().flat_map(|m| m.to_be_bytes()));
    let mut v = ((8 + b.len()) as u32).to_be_bytes().to_vec();
    v.extend(b"SA3D");
    v.extend(b);
    v
}

/// The box of a first-order ACN/SN3D track, 36 bytes, as the design's Appendix B and Google's injector write it.
#[rustfmt::skip]
const AMBIX_BOX: [u8; 36] = [
    0, 0, 0, 0x24, b'S', b'A', b'3', b'D',
    0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 4,
    0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3,
];

fn ambix() -> Sa3d {
    Sa3d {
        version: 0,
        kind: 0,
        order: 1,
        ordering: 0,
        norm: 0,
        map: vec![0, 1, 2, 3],
    }
}

/// The parse is strict: the AmbiX box as written; one of another version kept (its fields unknown); a box short of
/// its fields or of its channel map, or longer than the map, is None (ignored), whatever count it claims; 66 channels
/// at most (order 7 with head-locked stereo), so a map is never larger than that.
#[test]
fn sa3d_parse() {
    assert_eq!(sa3d(0, 0, 1, 0, 0, &[0, 1, 2, 3]), AMBIX_BOX);
    let p = &AMBIX_BOX[8..];
    assert_eq!(Sa3d::parse(p), Some(ambix()));
    for n in 0..p.len() {
        assert_eq!(Sa3d::parse(&p[..n]), None, "{n} bytes");
    }
    assert_eq!(
        Sa3d::parse(&[p, &[0]].concat()),
        None,
        "a byte past the map"
    );
    let mut huge = p[..12].to_vec();
    huge[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(Sa3d::parse(&huge), None, "a count past the box");
    let s = Sa3d::parse(&sa3d(0, 0x80, 1, 0, 0, &[0, 1, 2, 3, 4, 5])[8..]).unwrap();
    assert_eq!((s.kind, s.map.len()), (0x80, 6), "head-locked stereo");
    let most: Vec<u32> = (0..66).collect();
    let s = Sa3d::parse(&sa3d(0, 0x80, 7, 0, 0, &most)[8..]).unwrap();
    assert_eq!(s.map, most, "order 7 with head-locked stereo");
    let more: Vec<u32> = (0..67).collect();
    assert_eq!(
        Sa3d::parse(&sa3d(0, 0, 7, 0, 0, &more)[8..]),
        None,
        "67 channels"
    );
    for b in [&[1][..], &sa3d(2, 0, 1, 0, 0, &[0, 1, 2, 3])[8..]] {
        let s = Sa3d::parse(b).unwrap();
        assert_eq!((s.version, s.order, s.map.len()), (b[0], 0, 0));
    }
}

/// `Layout::of` for channel configurations 0–8: without a box by the configuration (the loudspeakers' planes as many
/// as the element decoder gives); first-order AmbiX in configuration 4 alone; every other box (each of AmbiX's fields
/// off alone among them) W alone in every configuration but 1 and 2, which ignore any box: from the channel the map
/// gives the first component, channel 0 where the configuration has no such channel; a malformed box, which the parse
/// drops, as none. The X5's convention is unconfirmed.
#[test]
fn layout_of() {
    use Layout::*;
    let f = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE;
    let (b, lfe) = (Channels::REAR_LEFT | Channels::REAR_RIGHT, Channels::LFE1);
    let s = Channels::SIDE_LEFT | Channels::SIDE_RIGHT;
    let plain = [
        (0, Mono(0)),
        (1, Mono(0)),
        (2, Stereo),
        (3, Speakers(f)),
        (4, Foa(&X5)),
        (5, Speakers(f | b)),
        (6, Speakers(f | lfe | b)),
        (7, Speakers(f | lfe | b | s)),
        (8, Mono(0)),
    ];
    for (c, want) in plain {
        assert_eq!(Layout::of(c, None), want, "configuration {c}");
        if let Speakers(cs) = want {
            assert_eq!(Some(cs.count() as u16), aacsplit::channels(c), "{c}");
        }
    }
    // a box on one or two channels: as without it
    let boxed = |c, other, none| match c {
        1 | 2 => none,
        _ => other,
    };
    for (c, none) in plain {
        let want = boxed(c, if c == 4 { Foa(&AMBIX) } else { Mono(0) }, none);
        assert_eq!(
            Layout::of(c, Some(&ambix())),
            want,
            "AmbiX, configuration {c}"
        );
    }
    let nine: Vec<u32> = (0..9).collect();
    let boxes = [
        ("second order", sa3d(0, 0, 2, 0, 0, &nine)),
        // one field off AmbiX's each
        ("order 2, four channels", sa3d(0, 0, 2, 0, 0, &[0, 1, 2, 3])),
        ("order 0, four channels", sa3d(0, 0, 0, 0, 0, &[0, 1, 2, 3])),
        (
            "head-locked bit, four channels",
            sa3d(0, 0x80, 1, 0, 0, &[0, 1, 2, 3]),
        ),
        ("FuMa ordering", sa3d(0, 0, 1, 1, 0, &[0, 1, 2, 3])),
        ("N3D", sa3d(0, 0, 1, 0, 1, &[0, 1, 2, 3])),
        (
            "a permuted map (W X Y Z)",
            sa3d(0, 0, 1, 0, 0, &[0, 2, 3, 1]),
        ),
        ("type 1", sa3d(0, 1, 1, 0, 0, &[0, 1, 2, 3])),
        ("three channels", sa3d(0, 0, 1, 0, 0, &[0, 1, 2])),
        // AmbiX's identity map of four, then two more
        ("six channels", sa3d(0, 0, 1, 0, 0, &[0, 1, 2, 3, 4, 5])),
        // two fields off
        (
            "head-locked stereo",
            sa3d(0, 0x80, 1, 0, 0, &[0, 1, 2, 3, 4, 5]),
        ),
        // another version: the parse zeroes the other fields
        ("version 1", sa3d(1, 0, 1, 0, 0, &[0, 1, 2, 3])),
    ];
    // the version alone off, by hand: `Sa3d::parse` zeroes the other fields of a box of another version
    let v1 = Sa3d {
        version: 1,
        ..ambix()
    };
    let other = (boxes.iter())
        .map(|(what, bx)| (*what, Sa3d::parse(&bx[8..]).unwrap()))
        .chain([("version 1, AmbiX's fields", v1)]);
    for (what, s) in other {
        for (c, none) in plain {
            assert_eq!(
                Layout::of(c, Some(&s)),
                boxed(c, Mono(0), none),
                "{what}, configuration {c}"
            );
        }
    }
    // W elsewhere (the map's first entry), where the configuration has that channel: 1 of 3, 3 of 4, 5 of 6
    for (map, w, has) in [
        ([1, 0, 2, 3], 1, 3..=7),
        ([3, 0, 1, 2], 3, 4..=7),
        ([5, 0, 1, 2], 5, 6..=7),
    ] {
        let s = Sa3d::parse(&sa3d(0, 0, 1, 0, 0, &map)[8..]).unwrap();
        for (c, none) in plain {
            let want = boxed(c, Mono(if has.contains(&c) { w } else { 0 }), none);
            assert_eq!(Layout::of(c, Some(&s)), want, "{map:?}, configuration {c}");
        }
    }
    let truncated = Sa3d::parse(&AMBIX_BOX[8..30]);
    for (c, want) in plain {
        assert_eq!(Layout::of(c, truncated.as_ref()), want, "truncated, {c}");
    }
    // W, and the dipoles as ACN's W Y Z X: x = c3, y = c1, z = c2
    let acn = [
        [0.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    assert_eq!(
        (X5.w, X5.axes, X5.eq, X5.known),
        (1.0, acn, Eq::Flat(1.0), false)
    );
    assert_eq!((AMBIX.w, AMBIX.axes, AMBIX.known), (1.0, acn, true));
}

/// Layouts tell `Foa`s apart by which static they are, not by their values: a twin of `X5`'s values is not `X5`, so
/// whatever values a calibration gives `X5`, it and `AMBIX` stay apart.
#[test]
fn foa_by_identity() {
    use Layout::*;
    static TWIN: super::Foa = super::Foa {
        w: 1.0,
        axes: ACN,
        eq: Eq::Flat(1.0),
        known: false,
    };
    assert_eq!(Foa(&X5), Foa(&X5));
    assert_eq!(Foa(&AMBIX), Foa(&AMBIX));
    assert_ne!(Foa(&TWIN), Foa(&X5), "X5's values");
    assert_ne!(Foa(&X5), Foa(&AMBIX));
    assert_eq!(Mono(1), Mono(1));
    assert_ne!(Mono(0), Mono(1));
    assert_ne!(Mono(0), Stereo);
    assert_ne!(Foa(&X5), Mono(0));
    let s = Channels::FRONT_LEFT | Channels::FRONT_RIGHT;
    assert_eq!(Speakers(s), Speakers(s));
    assert_ne!(Speakers(s), Speakers(s | Channels::FRONT_CENTRE));
}

/// Appends box `bx` to the first `mp4a` entry of the MP4 in `v` (after its `esds`), every box around it grown: the
/// workspace muxer writes `moov` last, so no sample moves.
fn insert(v: &mut Vec<u8>, bx: &[u8]) {
    let be = |v: &[u8], p: usize| u32::from_be_bytes(v[p..p + 4].try_into().unwrap()) as usize;
    let (mut at, mut end, mut outer) = (0, v.len(), vec![]);
    // each box, and its payload's bytes before its children
    let path = [
        (b"moov", 0),
        (b"trak", 0),
        (b"mdia", 0),
        (b"minf", 0),
        (b"stbl", 0),
        (b"stsd", 8),
        (b"mp4a", 28),
    ];
    for (k, head) in path {
        let mut p = at;
        while &v[p + 4..p + 8] != k {
            p += be(v, p);
            assert!(p + 8 <= end, "no {}", String::from_utf8_lossy(k));
        }
        outer.push(p);
        (at, end) = (p + 8 + head, p + be(v, p));
    }
    v.splice(end..end, bx.iter().copied());
    for p in outer {
        let n = (be(v, p) + bx.len()) as u32;
        v[p..p + 4].copy_from_slice(&n.to_be_bytes());
    }
}

/// The AAC track of a file the workspace muxer writes (configuration `cc`, three packets that need not decode), `bx`
/// appended inside its `mp4a`, through `Mp4::open`.
fn track(cc: u8, bx: &[u8]) -> Track {
    let f = fixtures().join(format!("sa3d-{cc}-{}-{}.m4a", bx.len(), std::process::id()));
    let mut x = Mux::create(&f).unwrap();
    let codec = Codec::Aac {
        asc: asc(cc).to_vec(),
        rate: 48000,
        ch: cc as u16,
    };
    let t = x.track(codec, 48000, 0, 0, false).unwrap();
    for k in 0..3 {
        x.write(t, &[0x5a; 16], k * 1024, k * 1024, 1024, true)
            .unwrap();
    }
    x.finish(false).unwrap();
    let mut v = std::fs::read(&f).unwrap();
    insert(&mut v, bx);
    std::fs::write(&f, &v).unwrap();
    let t = Mp4::open(&f).unwrap().tracks.swap_remove(0);
    std::fs::remove_file(&f).unwrap();
    assert_eq!((t.fourcc, t.samples.len()), (*b"mp4a", 3));
    t
}

/// A hand-built `SA3D` box in an `mp4a` (after `esds`), through `Mp4::open`: the track keeps it beside an unchanged
/// codec; configuration 4 with it is AmbiX, without it the X5's; `Aac::of` reads it (a configuration-2 track ignores
/// it: stereo), as `Aac::new` of its ASC alone cannot. A box short of its fields or of its channel map, or one whose
/// size runs past its `mp4a`, is ignored and the file opens.
#[test]
fn sa3d_through_mp4() {
    let plain = track(4, &[]);
    assert_eq!(plain.sa3d, None);
    assert_eq!(Layout::of(4, plain.sa3d.as_ref()), Layout::Foa(&X5));
    let t = track(4, &AMBIX_BOX);
    assert_eq!(t.sa3d, Some(ambix()));
    assert_eq!(t.codec, plain.codec, "the codec as without the box");
    assert_eq!(Layout::of(4, t.sa3d.as_ref()), Layout::Foa(&AMBIX));
    assert_eq!(Aac::of(&t).unwrap().layout, Layout::Foa(&AMBIX));
    assert_eq!(Aac::of(&plain).unwrap().layout, Layout::Foa(&X5));
    assert_eq!(Aac::new(&asc(4)).unwrap().layout, Layout::Foa(&X5));
    let mut fields = AMBIX_BOX[..14].to_vec();
    fields[3] = 14;
    let mut map = AMBIX_BOX[..20].to_vec();
    map[3] = 20;
    let mut long = AMBIX_BOX.to_vec();
    long[3] = 0x40;
    for (what, bx) in [
        ("short of its fields", fields),
        ("short of its map", map),
        ("past its mp4a", long),
    ] {
        let t = track(4, &bx);
        assert_eq!((&t.sa3d, &t.codec), (&None, &plain.codec), "{what}");
    }
    let t = track(2, &AMBIX_BOX);
    assert_eq!(t.sa3d, Some(ambix()));
    assert_eq!(
        Aac::of(&t).unwrap().layout,
        Layout::Stereo,
        "the box ignored"
    );
    assert_eq!(Aac::of(&track(2, &[])).unwrap().layout, Layout::Stereo);
    assert_eq!(Aac::new(&asc(2)).unwrap().layout, Layout::Stereo);
    let mut o = t.clone();
    o.codec = Codec::Other(*b"mp4a");
    let e = Aac::of(&o).err().unwrap();
    assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
}

/// An AAC track of `asc` and `sa3d` without samples, as `Mp4::open` would give it.
fn bare(asc: &[u8], sa3d: Option<Sa3d>) -> Track {
    Track {
        id: 1,
        handler: *b"soun",
        fourcc: *b"mp4a",
        codec: Codec::Aac {
            asc: asc.to_vec(),
            rate: 48000,
            ch: 0,
        },
        timescale: 48000,
        duration: 0,
        width: 0,
        height: 0,
        edits: vec![],
        samples: vec![],
        sa3d,
    }
}

/// `Aac::of` takes the configurations `Aac::new` takes (1–7), the layout and channels set, and refuses what it refuses
/// (0, 8–15, four channels of HE-AAC) with its kind and text, an AmbiX box or not.
#[test]
fn of_takes_like_new() {
    for c in 1..=7 {
        let (a, ch) = (asc(c), channels(c as u16).unwrap());
        let l = |x: Aac| (x.ch, x.layout);
        let want = (ch, Layout::of(c as u16, None));
        assert_eq!(l(Aac::new(&a).unwrap()), want, "configuration {c}");
        assert_eq!(l(Aac::of(&bare(&a, None)).unwrap()), want, "{c}: of");
        let boxed = Layout::of(c as u16, Some(&ambix()));
        let of = Aac::of(&bare(&a, Some(ambix()))).unwrap();
        assert_eq!(l(of), (ch, boxed), "{c}: with SA3D");
    }
    let no: Vec<Vec<u8>> = [0, 8, 9, 15]
        .iter()
        .map(|&c| asc(c).to_vec())
        .chain([vec![0x29, 0xa0]])
        .collect();
    for a in &no {
        let n = Aac::new(a).err().unwrap();
        assert_eq!(n.kind(), io::ErrorKind::Other, "{a:02x?}");
        for sa3d in [None, Some(ambix())] {
            let e = Aac::of(&bare(a, sa3d)).err();
            let e = e.unwrap_or_else(|| panic!("{a:02x?}: taken"));
            assert_eq!((e.kind(), e.to_string()), (n.kind(), n.to_string()));
        }
    }
}

/// `kind` and `channels` of every configuration, with an AmbiX box, with one of another map (W alone), without: a word
/// for what `Layout::of` makes of it; none for a layout the decoder refuses, or another codec.
#[test]
fn kinds() {
    let odd = Sa3d {
        map: vec![1, 0, 2, 3],
        ..ambix()
    };
    let k = |c: u8, s: Option<&Sa3d>| {
        let mut t = bare(&asc(c), s.cloned());
        if let Codec::Aac { ch, .. } = &mut t.codec {
            *ch = c as u16;
        }
        kind(&t)
    };
    let plain = [
        (0, None, None),
        (1, Some(1), Some("mono")),
        (2, Some(2), Some("stereo")),
        (3, Some(3), Some("surround")),
        (4, Some(4), Some("ambisonic")),
        (5, Some(5), Some("surround")),
        (6, Some(6), Some("surround")),
        (7, Some(8), Some("surround")),
        (8, None, None),
        (15, None, None),
    ];
    for (c, ch, want) in plain {
        assert_eq!(channels(c as u16), ch, "configuration {c}");
        assert_eq!(k(c, None), want, "configuration {c}");
        let boxed = if (3..=7).contains(&c) {
            Some("ambisonic")
        } else {
            want
        };
        for s in [&ambix(), &odd] {
            assert_eq!(k(c, Some(s)), boxed, "configuration {c}, {:?}", s.map);
        }
    }
    let mut t = bare(&asc(2), None);
    t.codec = Codec::Other(*b"sowt");
    assert_eq!(kind(&t), None);
}

/// Log lines come once: `Layout::of`'s about a box it does not take (the editor's preview makes a decoder at every play
/// and seek), and `check`'s where a recording's audio mode and its first AAC track disagree about 360° audio, once per
/// file; none where they agree, or without an AAC track.
#[test]
fn said_once() {
    assert!(once("said_once") && !once("said_once"));
    let odd = Sa3d {
        map: vec![2, 0, 1, 3],
        ..ambix()
    };
    let line = Layout::pick(5, Some(&odd)).1.unwrap();
    assert_eq!(Layout::of(5, Some(&odd)), Layout::Mono(2));
    assert!(!once(&line), "of() said it");
    let t = |c: u8| {
        let mut t = bare(&asc(c), None);
        if let Codec::Aac { ch, .. } = &mut t.codec {
            *ch = c as u16;
        }
        t
    };
    let p = |n: &str| Path::new("/said_once").join(n);
    let mut video = t(2);
    video.codec = Codec::Other(*b"hvc1");
    for (n, mode, ts, says) in [
        ("360", MODE, vec![video.clone(), t(4)], false),
        ("two", 9, vec![t(2)], false),
        ("none", 0, vec![t(2)], false),
        ("silent", MODE, vec![video], false),
        ("mode alone", MODE, vec![t(2)], true),
        ("four alone", 9, vec![t(4)], true),
        ("no mode", 0, vec![t(4)], true),
        // the first track decides, as for every consumer
        ("second", MODE, vec![t(4), t(2)], false),
    ] {
        assert_eq!(check(&p(n), mode, &ts), says, "{n}");
        assert!(!check(&p(n), mode, &ts), "{n}: again");
    }
    assert!(check(&p("another"), 9, &[t(4)]), "another file");
}

/// `stereo()` against `decode()` for one and two channels, bit-exact: mono on both sides, stereo as it is (the
/// workspace encoder's streams).
#[test]
fn stereo_of_one_and_two() {
    for (f, br) in [(&[300.0][..], 64000), (&[500.0, 700.0][..], 128000)] {
        let p = part(f, br, false, false);
        let ch = f.len();
        let (mut a, mut b) = (Aac::new(&p.asc).unwrap(), Aac::new(&p.asc).unwrap());
        assert_eq!(b.layout, [Layout::Mono(0), Layout::Stereo][ch - 1]);
        let (mut n, mut loud) = (0, 0f32);
        for au in &p.aus {
            let d = a.decode(au).unwrap();
            let s = b.stereo(au).unwrap();
            assert_eq!(s.len(), 2 * 1024, "{ch} channels");
            let want: Vec<u32> = match ch {
                1 => d.iter().flat_map(|x| [x.to_bits(); 2]).collect(),
                _ => d.iter().map(|x| x.to_bits()).collect(),
            };
            assert!(
                s.iter().map(|x| x.to_bits()).eq(want),
                "{ch} channels, AU {n}"
            );
            loud = d.iter().fold(loud, |m, x| m.max(x.abs()));
            n += 1;
        }
        println!("{ch} channels: {n} AUs bit-exact, peak {loud:.3}");
        assert!(loud > 0.2, "{ch} channels: silent");
    }
}

/// A box x5desk does not take plays W from the channel its map names first: a four-channel track (the workspace
/// encoder's elements joined) with a box that puts W in channel 1 gives [c1, c1] through `Aac::of`, bit-exact with
/// `decode()`. A two-channel track (500 and 700 Hz) with that box plays as decoded through `Aac::of`: the box ignored,
/// as before any consumer read it. A layout set by hand past the channels plays the last one.
#[test]
fn stereo_of_w_elsewhere() {
    let mut s = ambix();
    s.map = vec![1, 0, 2, 3];
    let aus = join(&parts(), CONFIGS[1].1);
    let (mut a, mut b) = (
        Aac::new(&asc(4)).unwrap(),
        Aac::of(&bare(&asc(4), Some(s.clone()))).unwrap(),
    );
    assert_eq!(b.layout, Layout::Mono(1));
    let mut apart = 0;
    for (n, au) in aus.iter().enumerate() {
        let d = a.decode(au).unwrap();
        let s = b.stereo(au).unwrap();
        let want = d.chunks_exact(4).flat_map(|f| [f[1].to_bits(); 2]);
        assert!(
            s.iter().map(|x| x.to_bits()).eq(want),
            "four channels, AU {n}"
        );
        apart += d.chunks_exact(4).filter(|f| f[0] != f[1]).count();
    }
    let p = part(&[500.0, 700.0], 128000, false, false);
    let (mut a, mut b) = (
        Aac::new(&p.asc).unwrap(),
        Aac::of(&bare(&p.asc, Some(s))).unwrap(),
    );
    assert_eq!(b.layout, Layout::Stereo);
    let mut two = 0;
    for (n, au) in p.aus.iter().enumerate() {
        let d = a.decode(au).unwrap();
        let s = b.stereo(au).unwrap();
        assert!(
            s.iter()
                .map(|x| x.to_bits())
                .eq(d.iter().map(|x| x.to_bits())),
            "two channels, AU {n}"
        );
        two += d.chunks_exact(2).filter(|f| f[0] != f[1]).count();
    }
    println!(
        "four channels: {} AUs, {apart} frames where c0 and c1 differ; two: {} AUs, {two}",
        aus.len(),
        p.aus.len()
    );
    assert!(apart > 1000 && two > 1000, "the channels alike");
    let (mut a, mut b) = (Aac::new(&p.asc).unwrap(), Aac::new(&p.asc).unwrap());
    b.layout = Layout::Mono(9);
    let d = a.decode(&p.aus[0]).unwrap();
    let want = d.chunks_exact(2).flat_map(|f| [f[1].to_bits(); 2]);
    let s = b.stereo(&p.aus[0]).unwrap();
    assert!(s.iter().map(|x| x.to_bits()).eq(want), "Mono(9)");
}

/// A layout set by hand that does not fit the channels still gives two samples a frame, the first two channels (one
/// on both sides), bit-exact: stereo of one channel or of four, loudspeakers of a count other than the track's.
#[test]
fn stereo_of_a_layout_set_by_hand() {
    let one = part(&[300.0], 64000, false, false);
    let four = join(&parts(), CONFIGS[1].1);
    let f3 = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE;
    let f51 = f3 | Channels::LFE1 | Channels::REAR_LEFT | Channels::REAR_RIGHT;
    for (what, sc, aus, l) in [
        ("stereo of one", one.asc, &one.aus, Layout::Stereo),
        ("5.1 of one", one.asc, &one.aus, Layout::Speakers(f51)),
        ("stereo of four", asc(4), &four, Layout::Stereo),
        ("3.0 of four", asc(4), &four, Layout::Speakers(f3)),
        ("5.1 of four", asc(4), &four, Layout::Speakers(f51)),
    ] {
        let (mut a, mut b) = (Aac::new(&sc).unwrap(), Aac::new(&sc).unwrap());
        b.layout = l;
        let ch = a.ch as usize;
        let (mut apart, mut loud) = (0, 0f32);
        for (n, au) in aus.iter().enumerate() {
            let d = a.decode(au).unwrap();
            let s = b.stereo(au).unwrap();
            assert_eq!(s.len(), 2 * 1024, "{what}: AU {n}");
            let want = d
                .chunks_exact(ch)
                .flat_map(|f| [f[0], f[1.min(ch - 1)]].map(f32::to_bits));
            assert!(s.iter().map(|x| x.to_bits()).eq(want), "{what}: AU {n}");
            apart += d
                .chunks_exact(ch)
                .filter(|f| f[0] != f[1.min(ch - 1)])
                .count();
            loud = d.iter().fold(loud, |m, x| m.max(x.abs()));
        }
        println!(
            "{what}: {} AUs, {apart} frames where c0 ≠ c1, peak {loud:.3}",
            aus.len()
        );
        assert!(loud > 0.1 && (ch == 1 || apart > 1000), "{what}");
    }
}

/// `stereo()` of every AU against `decode()`'s planes: [w·c0, w·c0] bit-exact (the X5's `w`, 1.0), c0's peak past
/// `min`.
fn w_on_both(asc: &[u8], aus: &[Vec<u8>], what: &str, min: f32) {
    let (mut a, mut b) = (Aac::new(asc).unwrap(), Aac::new(asc).unwrap());
    assert_eq!((b.ch, b.layout), (4, Layout::Foa(&X5)), "{what}");
    let mut loud = 0f32;
    for (k, au) in aus.iter().enumerate() {
        let d = a.decode(au).unwrap();
        let s = b.stereo(au).unwrap();
        let w = d.chunks_exact(4).flat_map(|f| [(X5.w * f[0]).to_bits(); 2]);
        assert!(s.iter().map(|x| x.to_bits()).eq(w), "{what}: AU {k}");
        loud = d.iter().step_by(4).fold(loud, |m, x| m.max(x.abs()));
    }
    println!("{what}: {} AUs W on both sides, peak {loud:.4}", aus.len());
    assert!(X5.w == 1.0 && loud > min, "{what}");
}

/// The first AAC track of `f`: its ASC and access units; it has no `SA3D`.
fn aac(f: &Path) -> (Vec<u8>, Vec<Vec<u8>>) {
    let m = Mp4::open(f).unwrap();
    let t = (m.tracks.iter())
        .find(|t| matches!(t.codec, Codec::Aac { .. }))
        .unwrap();
    let Codec::Aac { asc, .. } = &t.codec else {
        unreachable!()
    };
    let (mut aus, mut b) = (vec![], vec![]);
    for s in &t.samples {
        m.read(s, &mut b).unwrap();
        aus.push(b.clone());
    }
    assert_eq!(t.sa3d, None);
    (asc.clone(), aus)
}

/// Configuration 4 (the X5's layout): `stereo()` is W on both sides, exactly: the workspace
/// encoder's elements joined (always), the ffmpeg 4.0 fixture of the element decoder's tests (skipped without ffmpeg)
/// and the X5's 360° audio in `X5_SAMPLES` (a file not there is skipped).
#[test]
fn stereo_of_foa_is_w() {
    let parts = parts();
    w_on_both(&asc(4), &join(&parts, CONFIGS[1].1), "joined", 0.1);
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("no ffmpeg: the 4.0 fixture skipped");
    } else {
        let f = fixtures().join(format!("foa-quad-{}.m4a", std::process::id()));
        quad(&f, 48000, 1, false, &["-b:a", "256k", "-aac_pns", "0"]);
        let (asc, aus) = aac(&f);
        std::fs::remove_file(&f).unwrap();
        w_on_both(&asc, &aus, "ffmpeg 4.0", 0.1);
    }
    let Some(d) = samples() else { return };
    for name in ["v718.insv", "v718.lrv", "v722.insv"] {
        let p = d.join(name);
        if !p.exists() {
            eprintln!("{name}: not in X5_SAMPLES: skipped");
            continue;
        }
        let (asc, aus) = aac(&p);
        w_on_both(&asc, &aus, name, 0.0);
    }
}

/// `stereo()` of first-order ambisonics takes the static's own `w`: one of 0.5 gives [0.5·c0, 0.5·c0] bit-exact, not
/// c0 nor the X5's gain (the X5's and AmbiX's `w` are both 1.0, so the tests above cannot tell).
#[test]
fn stereo_of_foa_by_its_w() {
    static HALF: Foa = Foa {
        w: 0.5,
        axes: ACN,
        eq: Eq::Flat(1.0),
        known: false,
    };
    let aus = join(&parts(), CONFIGS[1].1);
    let (mut a, mut b) = (Aac::new(&asc(4)).unwrap(), Aac::new(&asc(4)).unwrap());
    b.layout = Layout::Foa(&HALF);
    let mut loud = 0;
    for (k, au) in aus.iter().enumerate() {
        let d = a.decode(au).unwrap();
        let s = b.stereo(au).unwrap();
        let w = d.chunks_exact(4).flat_map(|f| [(0.5 * f[0]).to_bits(); 2]);
        assert!(s.iter().map(|x| x.to_bits()).eq(w), "AU {k}");
        loud += d.iter().step_by(4).filter(|x| **x != 0.0).count();
    }
    println!(
        "{} AUs at half W, {loud} frames where W is not 0",
        aus.len()
    );
    assert!(loud > 1000, "W silent");
}

/// `x` (`ch` channels at 48 kHz) as a WAVE_FORMAT_EXTENSIBLE float file with channel mask `mask`.
fn wav(f: &Path, x: &[f32], ch: u16, mask: u32) {
    let data: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut v = b"RIFF".to_vec();
    v.extend((4 + 48 + 8 + data.len() as u32).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(40u32.to_le_bytes());
    v.extend(0xfffeu16.to_le_bytes());
    v.extend(ch.to_le_bytes());
    v.extend(48000u32.to_le_bytes());
    v.extend((48000 * 4 * ch as u32).to_le_bytes());
    v.extend((4 * ch).to_le_bytes());
    v.extend([32u16, 22, 32].iter().flat_map(|x| x.to_le_bytes()));
    v.extend(mask.to_le_bytes());
    // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    v.extend([
        3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    v.extend(b"data");
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    std::fs::write(f, v).unwrap();
}

/// Loudspeakers through `stereo()` equal music's downmix (ITU-R BS.775 by label: `music`'s `downmix` test) of the
/// same planes, bit-exact: configurations 3, 5, 6 (5.1) and 7, the workspace encoder's elements joined, each decoded
/// plane in a float WAV under the WAVE channel mask of ffmpeg's layout for that configuration (3.0, 5.0(back),
/// 5.1(back), 7.1), which music reads by symphonia's labels. The layout's mask is that same mask.
#[test]
fn speakers_as_music() {
    let parts = parts();
    for (k, mask) in [(0, 0x7), (2, 0x37), (3, 0x3f), (4, 0x63f)] {
        let (cc, els, _) = CONFIGS[k];
        let aus = join(&parts, els);
        let (mut a, mut b) = (Aac::new(&asc(cc)).unwrap(), Aac::new(&asc(cc)).unwrap());
        assert!(
            matches!(b.layout, Layout::Speakers(cs) if cs.bits() == mask),
            "configuration {cc}: {:?}",
            b.layout
        );
        let (mut planes, mut st) = (vec![], vec![]);
        for au in &aus {
            planes.extend_from_slice(a.decode(au).unwrap());
            st.extend_from_slice(b.stereo(au).unwrap());
        }
        let f = fixtures().join(format!("speakers-{cc}-{}.wav", std::process::id()));
        wav(&f, &planes, a.ch, mask);
        let m = music::load(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        let same = m
            .iter()
            .zip(&st)
            .filter(|(x, y)| x.to_bits() == y.to_bits())
            .count();
        println!(
            "configuration {cc}: {} frames, {same} of {} samples as music's, peak {:.3}",
            st.len() / 2,
            st.len(),
            st.iter().fold(0f32, |m, x| m.max(x.abs()))
        );
        assert_eq!(m.len(), st.len(), "configuration {cc}");
        assert_eq!(same, st.len(), "configuration {cc}");
    }
}
