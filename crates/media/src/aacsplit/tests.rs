use super::*;
use crate::{
    aacenc::{self, Enc},
    audio::Aac,
    mp4::{Codec, Mp4, asc_info},
    tests::fixtures,
};
use std::{cell::RefCell, f32::consts::TAU, process::Command, time::Instant};

/// Syntax features the parser met on this thread (`seen!`): CPEs with M/S bands chosen per band (all, and in short
/// windows), CPEs with M/S on every band, CPEs of two windows of their own, intensity bands (per group), channels with
/// noise bands, pulse data, TNS data (all, and in short windows), book 11 escapes, escaped DSE and FIL counts; the
/// largest max_sfb of long and of short windows.
#[derive(Default, Debug, Clone, Copy)]
pub(super) struct Seen {
    pub(super) ms: usize,
    pub(super) ms_short: usize,
    pub(super) ms_all: usize,
    pub(super) own_windows: usize,
    pub(super) intensity: usize,
    pub(super) noise: usize,
    pub(super) pulse: usize,
    pub(super) tns: usize,
    pub(super) tns_short: usize,
    pub(super) esc: usize,
    pub(super) dse_esc: usize,
    pub(super) fil_esc: usize,
    pub(super) sfb_long: usize,
    pub(super) sfb_short: usize,
}

thread_local! {
    pub(super) static SEEN: RefCell<Seen> = RefCell::default();
}

/// MSB-first bit writer.
#[derive(Default)]
struct Bw {
    b: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bw {
    fn put(&mut self, v: u32, n: u32) {
        (self.acc, self.n) = (self.acc << n | v as u64, self.n + n);
        while self.n >= 8 {
            self.n -= 8;
            self.b.push((self.acc >> self.n) as u8);
        }
    }

    /// A Huffman code in `aacenc::huff`'s form (`length << 24 | codeword`).
    fn code(&mut self, e: u32) {
        self.put(e & 0xff_ffff, e >> 24);
    }

    /// Bits `a..z` of `src`.
    fn copy(&mut self, src: &[u8], a: usize, z: usize) {
        for p in (a..z).step_by(16) {
            let k = (z - p).min(16) as u32;
            self.put(peek(src, p) >> (32 - k), k);
        }
    }

    /// END and zeros to the byte boundary.
    fn end(mut self) -> Vec<u8> {
        self.put(7, 3);
        self.put(0, (8 - self.n) % 8);
        self.b
    }
}

/// What `f` writes: its bytes (zeros to the byte boundary) and its length in bits.
fn bits(f: impl FnOnce(&mut Bw)) -> (Vec<u8>, usize) {
    let mut w = Bw::default();
    f(&mut w);
    let n = w.b.len() * 8 + w.n as usize;
    w.put(0, (8 - w.n) % 8);
    (w.b, n)
}

/// Every code of every book decodes to its value and takes its length; the trees are complete (a node per two
/// leaves less one); a code that is a prefix of another or a book with a code missing is refused.
#[test]
fn trees_decode_every_code() {
    for k in 0..12 {
        let book: &[u32] = if k == 0 { &huff::SCF } else { huff::CB[k] };
        let t = &trees()[k];
        assert_eq!(t.0.len(), book.len() - 1, "book {k}");
        for (v, &e) in book.iter().enumerate() {
            let (len, code) = (e >> 24, e & 0xff_ffff);
            // the code, then other bits
            let mut w = Bw::default();
            w.put(code, len);
            w.put(0x5a5a5a, 24);
            let b = w.end();
            let mut r = Rd {
                b: &b,
                p: 0,
                n: b.len() * 8,
            };
            assert_eq!(r.huff(t).unwrap(), v, "book {k} value {v}");
            assert_eq!(r.p, len as usize, "book {k} value {v}");
            // cut inside the code: an error, not a value
            let mut r = Rd {
                b: &b,
                p: 0,
                n: len as usize - 1,
            };
            assert!(r.huff(t).is_err(), "book {k} value {v} cut");
        }
        let mut dup = book.to_vec();
        dup.push(book[0]);
        assert!(Tree::new(&dup).is_none(), "book {k}: the same code twice");
        assert!(Tree::new(&book[1..]).is_none(), "book {k}: incomplete");
    }
    // a code that is a prefix of another: 0 and 01
    assert!(Tree::new(&[1 << 24, 2 << 24 | 1, 1 << 24 | 1]).is_none());
}

/// The scalefactor band tables: from 0 to 1024 (long) or 128 (short), rising in multiples of 4, with the standard's
/// band count for each sampling-frequency index; at 48 and 44.1 kHz the encoder's tables, written apart. Every value of
/// every rate against the stock decoder's: `top_bands`; against ffmpeg's decode, up to the bands its encoder codes:
/// `quad_matches_ffmpeg`.
#[test]
fn band_tables() {
    let long = [41, 41, 47, 49, 49, 51, 47, 47, 43, 43, 43, 40, 40];
    let short = [12, 12, 12, 14, 14, 14, 15, 15, 15, 15, 15, 15, 15];
    for sfi in 0..13u8 {
        let (l, s) = bands(sfi);
        for (t, n, end) in [(l, long[sfi as usize], 1024), (s, short[sfi as usize], 128)] {
            assert_eq!((t.len() - 1, t[0], t[n]), (n, 0, end), "index {sfi}");
            assert!(t.windows(2).all(|w| w[1] > w[0] && (w[1] - w[0]) % 4 == 0));
        }
    }
    for sfi in [3, 4] {
        let (l, s) = bands(sfi);
        assert!(
            l.iter().map(|&v| v as usize).eq(aacenc::LONG),
            "index {sfi}: long"
        );
        assert!(
            s.iter().map(|&v| v as usize).eq(aacenc::SHORT),
            "index {sfi}: short"
        );
    }
}

/// One channel's individual_channel_stream at sampling-frequency index `sfi` that codes every band up to the table's
/// top (`short`: eight short windows, one group), books 1 and 0 by turns, book 1 on the even bands if `even`: each band
/// offset bounds a band of book 1, so an offset 4 off moves a codeword across. Random book-1 quads from `seed`.
fn top_ics(w: &mut Bw, sfi: u8, short: bool, even: bool, seed: &mut u32) {
    let (l, s) = bands(sfi);
    let (t, sb, win) = if short { (s, 3, 8) } else { (l, 5, 1) };
    let n = t.len() - 1;
    w.put(100, 8); // global_gain
    if short {
        w.put(4, 4); // reserved bit, EIGHT_SHORT, window shape
        w.put(n as u32, 4);
        w.put(0x7f, 7);
    } else {
        w.put(0, 4);
        w.put(n as u32, 6);
        w.put(0, 1);
    }
    let coded = |b: &usize| (b % 2 == 0) == even;
    for b in 0..n {
        w.put((coded(&b) as u32) << sb | 1, 4 + sb); // a section of one band
    }
    for _ in (0..n).filter(coded) {
        w.code(huff::SCF[60]);
    }
    w.put(0, 3); // no pulse, TNS, gain control
    for b in (0..n).filter(coded) {
        for _ in 0..(t[b + 1] - t[b]) as usize * win / 4 {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            w.code(huff::CB[1][(*seed >> 8) as usize % 81]);
        }
    }
}

/// Every band offset of every sampling-frequency index, long and short windows, against the stock decoder's own
/// tables: AUs of configuration 4 whose elements code every band up to the top (`top_ics`: SCE 0 long, the CPE's
/// channels of windows of their own long and short, SCE 1 short, each window kind with book 1 on the even bands and on
/// the odd ones). One value of ours that is not the stock decoder's ends an element elsewhere than it does: each plane
/// must be bit-exact with its element decoded alone, and not silent. Two wrong values that make up for each other
/// (neighbours 4 off alike: a band of book 1 gains a codeword, the next one of book 1 loses one) can end it in the
/// same place; only `quad_matches_ffmpeg` sees those.
#[test]
fn top_bands() {
    for sfi in 0..13u8 {
        let asc = |cc: u8| [0x10 | sfi >> 1, (sfi & 1) << 7 | cc << 3];
        let mut seed = sfi as u32 + 1;
        let (mut joined, mut alone) = (vec![], [vec![], vec![], vec![]]);
        for _ in 0..3 {
            let els = [
                bits(|w| {
                    w.put(0, 3 + 4); // SCE, tag 0
                    top_ics(w, sfi, false, true, &mut seed);
                }),
                bits(|w| {
                    w.put(1 << 5, 8); // CPE, tag 0, no common window
                    top_ics(w, sfi, false, false, &mut seed);
                    top_ics(w, sfi, true, true, &mut seed);
                }),
                bits(|w| {
                    w.put(1, 3 + 4); // SCE, tag 1
                    top_ics(w, sfi, true, false, &mut seed);
                }),
            ];
            let mut j = Bw::default();
            for ((b, n), alone) in els.iter().zip(&mut alone) {
                j.copy(b, 0, *n);
                let mut a = Bw::default();
                a.copy(b, 0, *n);
                alone.push(a.end());
            }
            joined.push(j.end());
        }
        let mut a = Aac::new(&asc(4)).unwrap();
        let mut got = vec![];
        for au in &joined {
            got.extend_from_slice(a.decode(au).unwrap_or_else(|e| panic!("index {sfi}: {e}")));
        }
        let one = |cc: u8, aus: &[Vec<u8>]| decode(&mut Aac::new(&asc(cc)).unwrap(), aus);
        let want = [one(1, &alone[0]), one(2, &alone[1]), one(1, &alone[2])];
        // configuration 4: the CPE's L and R, SCE 0, SCE 1
        for (p, (el, k, ch)) in [(1, 0, 2), (1, 1, 2), (0, 0, 1), (2, 0, 1)]
            .into_iter()
            .enumerate()
        {
            let (g, w) = (
                got.iter().skip(p).step_by(4),
                want[el].iter().skip(k).step_by(ch),
            );
            assert!(
                g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
                "index {sfi} plane {p}"
            );
            assert!(
                got.iter().skip(p).step_by(4).any(|&x| x != 0.0),
                "index {sfi} plane {p} silent"
            );
        }
    }
}

/// One element stream of the workspace encoder: its access units, each one's channel element in bits, its ASC.
pub(crate) struct Part {
    pub(crate) aus: Vec<Vec<u8>>,
    bits: Vec<usize>,
    pub(crate) asc: [u8; 2],
    ch: usize,
}

const SECS: usize = 2;

/// `f` Hz at 0.3 per channel (one or two), 48 kHz; `clicks`: a decaying noise burst every 0.25 s on top.
pub(crate) fn part(f: &[f32], br: u32, long_only: bool, clicks: bool) -> Part {
    let (ch, n) = (f.len(), 48000 * SECS);
    let mut pcm: Vec<f32> = (0..n * ch)
        .map(|i| (TAU * f[i % ch] * (i / ch) as f32 / 48000.0).sin() * 0.3)
        .collect();
    let mut seed = 7u32;
    for at in (6000..n - 600).step_by(12000).filter(|_| clicks) {
        for i in 0..480 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            pcm[(at + i) * ch] +=
                ((seed >> 9) as f32 / (1 << 23) as f32 - 0.5) * (-(i as f32) / 80.0).exp();
        }
    }
    let mut e = Enc::new(48000, ch as u16, br).unwrap();
    e.long_only = long_only;
    let mut aus = vec![];
    e.push(&pcm, |a, _, _| aus.push(a.to_vec()));
    e.finish(|a, _, _| aus.push(a.to_vec()));
    assert_eq!(e.elems.len(), aus.len());
    Part {
        aus,
        bits: e.elems.clone(),
        asc: e.asc(),
        ch,
    }
}

/// The parts: C (300 Hz), pairs P0 (500, 700), P1 (1100, 1300), P2 (1500, 1700), S (900 Hz and clicks: short
/// windows), LFE (100 Hz, long windows only).
pub(crate) fn parts() -> Vec<(Part, &'static [f32])> {
    const F: [&[f32]; 6] = [
        &[300.0],
        &[500.0, 700.0],
        &[1100.0, 1300.0],
        &[1500.0, 1700.0],
        &[900.0],
        &[100.0],
    ];
    vec![
        (part(F[0], 64000, false, false), F[0]),
        (part(F[1], 128000, false, false), F[1]),
        (part(F[2], 128000, false, false), F[2]),
        (part(F[3], 128000, false, false), F[3]),
        (part(F[4], 64000, false, true), F[4]),
        (part(F[5], 64000, true, false), F[5]),
    ]
}

const C: usize = 0;
const P0: usize = 1;
const P1: usize = 2;
const P2: usize = 3;
const S: usize = 4;
const L: usize = 5;

/// Configurations 3–7 as joined: each element's part, id and tag in bitstream order; each plane's part and channel in
/// ffmpeg 8.1's order (3.0, 4.0, 5.0(back), 5.1(back), 7.1: FL FR FC LFE BL BR SL SR).
pub(crate) const CONFIGS: [(u8, &[(usize, u8, u32)], &[(usize, usize)]); 5] = [
    (3, &[(C, SCE, 0), (P0, CPE, 0)], &[(P0, 0), (P0, 1), (C, 0)]),
    (
        4,
        &[(C, SCE, 0), (P0, CPE, 0), (S, SCE, 1)],
        &[(P0, 0), (P0, 1), (C, 0), (S, 0)],
    ),
    (
        5,
        &[(C, SCE, 0), (P0, CPE, 0), (P1, CPE, 1)],
        &[(P0, 0), (P0, 1), (C, 0), (P1, 0), (P1, 1)],
    ),
    (
        6,
        &[(C, SCE, 0), (P0, CPE, 0), (P1, CPE, 1), (L, LFE, 0)],
        &[(P0, 0), (P0, 1), (C, 0), (L, 0), (P1, 0), (P1, 1)],
    ),
    (
        7,
        &[
            (C, SCE, 0),
            (P0, CPE, 0),
            (P1, CPE, 1),
            (P2, CPE, 2),
            (L, LFE, 0),
        ],
        &[
            (P0, 0),
            (P0, 1),
            (C, 0),
            (L, 0),
            (P2, 0),
            (P2, 1),
            (P1, 0),
            (P1, 1),
        ],
    ),
];

/// Access units of the elements `els`: per frame the parts' elements, each with its id and tag set, then END. In odd
/// frames a DSE (byte-aligned) follows the first element; every other frame ends in a FIL, every fourth one's count
/// escaped.
pub(crate) fn join(parts: &[(Part, &[f32])], els: &[(usize, u8, u32)]) -> Vec<Vec<u8>> {
    (0..parts[0].0.aus.len())
        .map(|k| {
            let mut w = Bw::default();
            for (i, &(j, id, tag)) in els.iter().enumerate() {
                let p = &parts[j].0;
                w.put(id as u32, 3);
                w.put(tag, 4);
                w.copy(&p.aus[k], 7, p.bits[k]);
                if i == 0 && k % 2 == 1 {
                    w.put(4 << 5 | 1 << 1 | 1, 8); // DSE, tag 1, byte-aligned
                    w.put(3, 8);
                    w.put(0, (8 - w.n) % 8);
                    w.put(0x5a5a5a, 24);
                }
            }
            match k % 4 {
                0 => w.put(6 << 4 | 2, 7),             // FIL of 2 bytes, EXT_FILL
                2 => w.put(6 << 12 | 15 << 8 | 6, 15), // of 15 + 6 − 1
                _ => {}
            }
            for _ in 0..[2, 0, 20, 0][k % 4] {
                w.put(0, 8);
            }
            w.end()
        })
        .collect()
}

pub(crate) fn asc(cc: u8) -> [u8; 2] {
    [0x11, 0x80 | cc << 3] // AAC-LC, 48 kHz
}

/// Every access unit through one decoder, interleaved.
fn decode(a: &mut Aac, aus: &[Vec<u8>]) -> Vec<f32> {
    let (mut v, ch) = (vec![], a.ch as usize);
    for (k, au) in aus.iter().enumerate() {
        let d = a.decode(au).unwrap_or_else(|e| panic!("AU {k}: {e}"));
        assert_eq!(d.len(), 1024 * ch, "AU {k}");
        v.extend_from_slice(d);
    }
    v
}

/// Power of `f` Hz in channel `c` of `x` (`ch` channels, from frame 2048 on), at 48 kHz.
fn power(x: &[f32], ch: usize, c: usize, f: f32) -> f64 {
    power_at(x, ch, c, f / 48000.0)
}

/// … of `f` cycles per sample.
fn power_at(x: &[f32], ch: usize, c: usize, f: f32) -> f64 {
    let w = 2.0 * (std::f64::consts::TAU * f as f64).cos();
    let (mut s1, mut s2) = (0f64, 0f64);
    for v in x.iter().skip(2048 * ch + c).step_by(ch) {
        (s1, s2) = (*v as f64 + w * s1 - s2, s1);
    }
    s1 * s1 + s2 * s2 - w * s1 * s2
}

/// SNR of channel `xc` of `x` against channel `rc` of `r` (dB), `ch` channels.
fn snr(r: &[f32], rc: usize, x: &[f32], xc: usize, ch: usize) -> f64 {
    let (mut s, mut n) = (0f64, 0f64);
    for (a, b) in (r.iter().skip(rc).step_by(ch)).zip(x.iter().skip(xc).step_by(ch)) {
        (s, n) = (s + (*a as f64).powi(2), n + (*a as f64 - *b as f64).powi(2));
    }
    10.0 * (s / n.max(1e-300)).log10()
}

/// SNR of `x` against `r` (dB) per channel.
fn snrs(r: &[f32], x: &[f32], ch: usize) -> Vec<f64> {
    (0..ch).map(|c| snr(r, c, x, c, ch)).collect()
}

/// Each channel of `x` against the channel of `r` it matches best: that channel and the SNR (dB).
fn matched(r: &[f32], x: &[f32], ch: usize) -> Vec<(usize, f64)> {
    (0..ch)
        .map(|c| {
            (0..ch)
                .map(|d| (d, snr(r, d, x, c, ch)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
        })
        .collect()
}

/// ffprobe's channel layout of `f`'s first audio stream, or None without ffprobe.
fn layout(f: &std::path::Path) -> Option<String> {
    let o = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries"])
        .args(["stream=channel_layout", "-of", "csv=p=0"])
        .arg(f)
        .output()
        .ok()?;
    let l = String::from_utf8_lossy(&o.stdout).trim().to_string();
    o.status.success().then_some(l)
}

/// ffmpeg's decode of `f` as f32 (`pre`: its options before `-i`), or None without ffmpeg.
fn ffmpeg(pre: &[&str], f: &std::path::Path) -> Option<Vec<f32>> {
    let o = Command::new("ffmpeg")
        .args(["-v", "error"])
        .args(pre)
        .arg("-i")
        .arg(f)
        .args(["-map", "0:a:0", "-f", "f32le", "-"])
        .output()
        .ok()?;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(
        o.stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect(),
    )
}

/// `aus` of channel configuration `cc` (AAC-LC, 48 kHz) to `f` as ADTS.
fn write_adts(f: &std::path::Path, aus: &[Vec<u8>], cc: u8) {
    let mut b = vec![];
    for au in aus {
        let n = au.len() + 7;
        b.extend_from_slice(&[0xff, 0xf1, 0x4c | cc >> 2, (cc & 3) << 6 | (n >> 11) as u8]);
        b.extend_from_slice(&[(n >> 3) as u8, ((n & 7) << 5 | 0x1f) as u8, 0xfc]);
        b.extend_from_slice(au);
    }
    std::fs::write(f, b).unwrap();
}

/// The workspace encoder's mono and stereo elements joined into AUs of configurations 3–7 (S having short windows,
/// the LFE an SCE's syntax under id 3; DSEs and FILs between them): one decoder gives each plane bit-exact as its part
/// decoded alone, in ffmpeg's order, each carrying its own tone. With the ffmpeg CLI, the same AUs as ADTS decode in
/// ffmpeg to the same planes (> 120 dB per channel), which checks the order and the joins against another decoder;
/// configuration 7 in that order only where ffprobe calls it 7.1, as ffmpeg 8.1 does (an ffmpeg that labels it
/// otherwise, such as 7.1(wide) with the first CPE on FLC FRC, maps the pairs elsewhere): else each plane matches one
/// channel of ffmpeg's, in any order. The pairs carry M/S chosen per band, in long windows above all (the parser's
/// count is the encoder's, asserted), so ffmpeg checks it whatever its own encoder writes. Prints the decode's cost.
#[test]
fn joined_elements() {
    let parts = parts();
    let shorts = parts[S].0.aus.iter().filter(|a| a[2] >> 6 == 2).count();
    assert!(shorts >= 4, "S has {shorts} eight-short frames");
    // each part alone: 1 or 2 channels, symphonia's decoder
    let alone: Vec<Vec<f32>> = parts
        .iter()
        .map(|(p, _)| decode(&mut Aac::new(&p.asc).unwrap(), &p.aus))
        .collect();
    for &(cc, els, planes) in &CONFIGS {
        let aus = join(&parts, els);
        let mut a = Aac::new(&asc(cc)).unwrap();
        let ch = planes.len();
        assert_eq!((a.ch as usize, a.rate), (ch, 48000), "configuration {cc}");
        // the pairs' M/S as the encoder wrote it: per band in long windows, in short ones, on every band
        let mut want = [0; 3];
        for &(j, _, _) in els.iter().filter(|e| e.1 == CPE) {
            for au in &parts[j].0.aus {
                match ms_mode(au) {
                    (false, 1) => want[0] += 1,
                    (true, 1) => want[1] += 1,
                    (_, 2) => want[2] += 1,
                    _ => {}
                }
            }
        }
        SEEN.take();
        let t0 = Instant::now();
        let got = decode(&mut a, &aus);
        let ms = t0.elapsed().as_secs_f64() * 1e3 / SECS as f64;
        let seen = SEEN.take();
        let met = [seen.ms - seen.ms_short, seen.ms_short, seen.ms_all];
        assert_eq!(
            met, want,
            "configuration {cc}: CPEs with M/S (per band long, short, all bands)"
        );
        assert!(
            want[0] > 0,
            "configuration {cc}: no per-band M/S in long windows"
        );
        let msn = format!(
            "{} and {} CPEs with per-band M/S in long and short windows",
            want[0], want[1]
        );
        for (p, &(j, c)) in planes.iter().enumerate() {
            let pch = parts[j].0.ch;
            let same = (got.iter().skip(p).step_by(ch))
                .zip(alone[j].iter().skip(c).step_by(pch))
                .filter(|(x, y)| x.to_bits() == y.to_bits())
                .count();
            assert_eq!(same, got.len() / ch, "configuration {cc} plane {p}");
            let f = parts[j].1[c];
            let own = power(&got, ch, p, f);
            for (k, &(i, d)) in planes.iter().enumerate().filter(|&(k, _)| k != p) {
                let g = parts[i].1[d];
                assert!(
                    own > 100.0 * power(&got, ch, p, g),
                    "configuration {cc} plane {p}: {f} Hz vs {g} Hz ({k})"
                );
            }
        }
        // the same AUs as ADTS in ffmpeg
        let adts = fixtures().join(format!("joined-{cc}-{}.aac", std::process::id()));
        write_adts(&adts, &aus, cc);
        let ff = ffmpeg(&[], &adts);
        let lay = layout(&adts);
        std::fs::remove_file(&adts).unwrap();
        let Some(ff) = ff else {
            println!(
                "configuration {cc}: {ch} planes bit-exact, {msn}, {ms:.2} ms per s; no ffmpeg: not compared"
            );
            continue;
        };
        assert_eq!(ff.len(), got.len(), "configuration {cc}: ffmpeg's length");
        if cc == 7 && lay.as_deref() != Some("7.1") {
            let m = matched(&ff, &got, ch);
            println!(
                "configuration 7 ({msn}): ffmpeg's layout {lay:?}, not 7.1: each plane's channel and SNR in its decode \
                 {m:.1?}"
            );
            let mut c: Vec<usize> = m.iter().map(|m| m.0).collect();
            c.sort();
            c.dedup();
            assert!(
                c.len() == ch && m.iter().all(|m| m.1 > 120.0),
                "configuration 7"
            );
            continue;
        }
        let s = snrs(&ff, &got, ch);
        println!(
            "configuration {cc}: {ch} planes bit-exact, {msn}, {ms:.2} ms per s; against ffmpeg {s:.1?} dB"
        );
        assert!(s.iter().all(|&s| s > 120.0), "configuration {cc}");
    }
    // the cost per second of audio, 4 channels (configuration 4) and 2 (P0 alone), five passes each
    let aus = join(&parts, CONFIGS[1].1);
    let time = |asc: &[u8], aus: &[Vec<u8>]| {
        let mut a = Aac::new(asc).unwrap();
        let t0 = Instant::now();
        for _ in 0..5 {
            a.reset();
            for au in aus {
                a.decode(au).unwrap();
            }
        }
        t0.elapsed().as_secs_f64() * 1e3 / (5 * SECS) as f64
    };
    let (four, two) = (
        time(&asc(4), &aus),
        time(&parts[P0].0.asc, &parts[P0].0.aus),
    );
    println!(
        "decode cost ({} build, media at its profile's opt level): 4 channels {four:.2} ms per s of audio, 2 channels \
         {two:.2} ms per s",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}

/// `n` damaged copies of `aus` (fixed `seed`) through one decoder of `asc`: truncated, bits flipped, garbage, bytes
/// overwritten, two AUs spliced, garbage appended. Each gives an error or a frame of the right length (never a panic
/// or a hang), and an undamaged AU after one decodes. Returns the counts of frames and errors.
fn damage(asc: &[u8], aus: &[Vec<u8>], n: usize, seed: u32) -> (usize, usize) {
    let mut a = Aac::new(asc).unwrap();
    let ch = a.ch as usize;
    let mut s = seed;
    let mut rnd = |m: usize| {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 8) as usize % m.max(1)
    };
    let (mut ok, mut bad) = (0, 0);
    for i in 0..n {
        let k = rnd(aus.len());
        let mut p = aus[k].clone();
        let flip = |p: &mut Vec<u8>, b: usize| p[b / 8] ^= 0x80 >> (b % 8);
        match i % 6 {
            0 => p.truncate(rnd(p.len())),
            1 => {
                for _ in 0..1 + rnd(8) {
                    let b = rnd(p.len() * 8);
                    flip(&mut p, b);
                }
            }
            2 => p = (0..rnd(2048)).map(|_| rnd(256) as u8).collect(),
            3 => {
                let at = rnd(p.len());
                let len = rnd(p.len() - at + 1);
                p[at..at + len].fill(rnd(256) as u8);
            }
            4 => {
                p.truncate(rnd(p.len()));
                let q = &aus[rnd(aus.len())];
                p.extend_from_slice(&q[rnd(q.len())..]);
            }
            _ => {
                let b = rnd(p.len() * 8);
                flip(&mut p, b);
                p.extend((0..rnd(64)).map(|_| rnd(256) as u8));
            }
        }
        match a.decode(&p) {
            Ok(d) => {
                assert_eq!(d.len(), 1024 * ch, "case {i}");
                ok += 1;
            }
            Err(_) => bad += 1,
        }
        if i % 10 == 9 {
            let k = rnd(aus.len());
            assert!(a.decode(&aus[k]).is_ok(), "AU {k} after case {i}");
        }
        if i % 97 == 0 {
            a.reset();
        }
    }
    (ok, bad)
}

/// Malformed input on the element path: 6000 damaged AUs of configurations 4 and 7 (the joined elements), and ASCs
/// of random bytes; an error or a frame of the right length, never a panic, a hang or a huge allocation.
#[test]
fn malformed_input() {
    let parts = parts();
    let t0 = Instant::now();
    for (&(cc, els, _), seed) in [&CONFIGS[1], &CONFIGS[4]].into_iter().zip([1, 2]) {
        let (ok, bad) = damage(&asc(cc), &join(&parts, els), 3000, seed);
        println!("configuration {cc}: 3000 damaged AUs, {ok} decoded, {bad} errors");
        assert!(bad > 1000 && ok > 100, "configuration {cc}");
    }
    let mut s = 3u32;
    let (mut ok, mut n) = (0, 0);
    for len in 0..6 {
        for _ in 0..500 {
            let b: Vec<u8> = (0..len)
                .map(|_| {
                    s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                    (s >> 24) as u8
                })
                .collect();
            if let Ok(a) = Aac::new(&b) {
                assert!(
                    (1..=8).contains(&a.ch) && a.ch != 7,
                    "{b:02x?}: {} channels",
                    a.ch
                );
                ok += 1;
            }
            n += 1;
        }
    }
    println!(
        "{n} random ASCs: {ok} taken; all in {:.2} s",
        t0.elapsed().as_secs_f64()
    );
}

/// How many channel elements of `aus` are in eight short windows.
fn short_elements(aus: &[Vec<u8>], layout: &[(u8, [u8; 2])], bands: (&[u16], &[u16])) -> usize {
    let mut n = 0;
    for au in aus {
        let mut sp = vec![];
        spans(au, layout, bands, &mut sp).unwrap();
        for (a, _) in sp {
            // window_sequence after id and tag, a CPE's common_window, a global_gain unless common, the reserved bit
            let cpe = peek(au, a) >> 29 == 1;
            let at = a + 7 + cpe as usize + 8 * (!cpe || peek(au, a + 7) >> 31 == 0) as usize + 1;
            n += (peek(au, at) >> 30 == 2) as usize;
        }
    }
    n
}

/// The workspace encoder's CPE `au` (from its id): whether in eight short windows, and its ms_mask_present.
fn ms_mode(au: &[u8]) -> (bool, u32) {
    // after id, tag and common_window (always 1): the reserved bit, window_sequence, window_shape, then max_sfb in 4
    // bits and the grouping in 7 (short), or max_sfb in 6 and the prediction bit (long)
    let short = peek(au, 9) >> 30 == 2;
    (short, peek(au, if short { 23 } else { 19 }) >> 30)
}

/// ffmpeg's 4.0 AAC at `rate` Hz, `secs` long, encoded with `opts`, to `f` (four signals: tones; noise bursts shared by
/// the pair, for M/S and intensity; faster ones, for TNS; a tone burst train, for short windows; `noise`: steady noise
/// on each, for PNS); their tones.
pub(crate) fn quad(
    f: &std::path::Path,
    rate: u32,
    secs: u32,
    noise: bool,
    opts: &[&str],
) -> [f64; 4] {
    // a quarter of each rate: tones of 1/48 … 1/160 cycles per sample, bursts at 1/16
    let q = rate as f64 / 4.0;
    let tones = [q / 12.0, q / 8.0, q / 5.5, q / 40.0];
    let n = if noise { "+0.3*(random(3)-0.5)" } else { "" };
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "aevalsrc=exprs=0.3*sin(2*PI*{}*t)+0.4*(random(2)-0.5)*exp(-40*mod(t\\,0.1)){n}\
             |0.3*sin(2*PI*{}*t)+0.4*(random(2)-0.5)*exp(-40*mod(t\\,0.1)){n}\
             |0.3*sin(2*PI*{}*t)+0.3*(random(1)-0.5)*exp(-300*mod(t\\,0.021)){n}\
             |0.2*sin(2*PI*{}*t)+0.5*sin(2*PI*{q}*t)*lt(mod(t\\,0.5)\\,0.02){n}:s={rate}:d={secs}:c=4.0",
            tones[0],
            tones[1],
            tones[2],
            tones[3],
        ))
        .args(["-c:a", "aac"])
        .args(opts)
        .arg(f)
        .status()
        .is_ok_and(|s| s.success());
    assert!(made, "{rate} Hz: ffmpeg could not make the 4.0 fixture");
    tones
}

/// `f`'s AAC track through the MP4 demuxer and the element path (the syntax features the parser met), and ffmpeg's
/// decode of it (its edit list ignored); `f` is removed.
fn quad_decode(f: &std::path::Path) -> (Vec<u8>, Vec<Vec<u8>>, Vec<f32>, Seen, Vec<f32>) {
    let m = Mp4::open(f).unwrap();
    let Codec::Aac { asc, .. } = &m.tracks[0].codec else {
        panic!()
    };
    let (mut aus, mut b) = (vec![], vec![]);
    for s in &m.tracks[0].samples {
        m.read(s, &mut b).unwrap();
        aus.push(b.clone());
    }
    let mut a = Aac::new(asc).unwrap();
    assert_eq!(a.ch, 4, "ASC {asc:02x?}");
    SEEN.take();
    let got = decode(&mut a, &aus);
    let seen = SEEN.take();
    let ff = ffmpeg(&["-ignore_editlist", "1"], f).unwrap();
    std::fs::remove_file(f).unwrap();
    (asc.clone(), aus, got, seen, ff)
}

/// ffmpeg-made 4.0 streams at every standard rate (PNS off, its noise not being ffmpeg's; the cutoff at half the rate,
/// so that the encoder codes the top bands), through the MP4 demuxer and the element path, against ffmpeg's decode of
/// every packet: the same length, > 120 dB per channel, tone k loudest in channel k. This checks each rate's band
/// tables against another decoder up to the highest band its encoder coded (printed, long and short windows: the
/// encoder's choice; `top_bands` checks every band against the stock decoder's); over all rates the streams have short
/// windows, intensity bands and escapes (asserted); M/S bits per band (ffmpeg turns M/S off above three channels: 8.1
/// sets them on intensity bands alone, inverting them, 9.1 sets none), CPEs of windows of their own and TNS data are
/// printed, the encoder's choice (`joined_elements` compares M/S with ffmpeg and `mid_side_matches_ffmpeg` the mask
/// over intensity bands, whatever its encoder writes; `rare_syntax` covers the other two). Then 3000 damaged AUs of the
/// 48 kHz one. Last, PNS on (ffmpeg's default) at a low bit rate: the noise positions parse (every packet decodes, the
/// length is ffmpeg's, each channel's tone is loudest there; the noise itself is each element's own). Skipped without
/// ffmpeg.
#[test]
fn quad_matches_ffmpeg() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let rates = [
        48000, 96000, 88200, 64000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let loudest = |got: &[f32], rate: u32, tones: &[f64; 4]| {
        for (k, &t) in tones.iter().enumerate() {
            let p: Vec<f64> = (0..4)
                .map(|c| power_at(got, 4, c, (t / rate as f64) as f32))
                .collect();
            assert!(
                (0..4).all(|c| c == k || p[k] > 100.0 * p[c]),
                "{rate} Hz, {t} Hz: {p:?}"
            );
        }
    };
    // short windows, M/S, own windows, intensity, TNS, escapes over all rates
    let (mut sum, mut damaged) = ([0; 6], None);
    for rate in rates {
        let f = fixtures().join(format!("quad-{rate}-{}.m4a", std::process::id()));
        let secs = if rate == 48000 { 3 } else { 1 };
        let cut = (rate / 2).to_string();
        let opts = ["-b:a", "256k", "-aac_pns", "0", "-cutoff", &cut];
        let tones = quad(&f, rate, secs, false, &opts);
        let (asc, aus, got, seen, ff) = quad_decode(&f);
        let s = snrs(&ff, &got, 4);
        let b = bands(asc[0] << 1 & 14 | asc[1] >> 7);
        let shorts = short_elements(&aus, LAYOUTS[1], b);
        // the bands checked against ffmpeg: up to the highest max_sfb, long and short, of the table's
        let top = [
            (seen.sfb_long, b.0.len() - 1),
            (seen.sfb_short, b.1.len() - 1),
        ];
        println!(
            "4.0 at {rate} Hz: {} packets ({shorts} elements in short windows), {} frames (ffmpeg {}), SNR {s:.1?} dB; \
             max_sfb (long, short) {top:?} of the bands; {seen:?}",
            aus.len(),
            got.len() / 4,
            ff.len() / 4
        );
        if top.iter().any(|&(m, n)| m < n) {
            eprintln!("{rate} Hz: this ffmpeg left the top bands out: top_bands covers them");
        }
        assert_eq!(got.len(), ff.len(), "{rate} Hz");
        assert_eq!(got.len(), aus.len() * 4096, "{rate} Hz");
        assert!(s.iter().all(|&s| s > 120.0), "{rate} Hz");
        loudest(&got, rate, &tones);
        let n = [
            shorts,
            seen.ms,
            seen.own_windows,
            seen.intensity,
            seen.tns,
            seen.esc,
        ];
        for (s, n) in sum.iter_mut().zip(n) {
            *s += n;
        }
        if rate == 48000 {
            damaged = Some((asc, aus));
        }
    }
    // what the encoder chose to write: short windows, intensity bands and escapes from any ffmpeg; the rest may be none
    let [shorts, ms, own, intensity, tns, esc] = sum;
    println!(
        "all rates: {shorts} elements in short windows, {ms} CPEs with per-band M/S, {own} CPEs of windows of their \
         own, {intensity} intensity bands, {tns} TNS data, {esc} escapes"
    );
    assert!([shorts, intensity, esc].iter().all(|&n| n > 0), "{sum:?}");
    for (n, what, who) in [
        (
            ms,
            "CPE with per-band M/S",
            "joined_elements and mid_side_matches_ffmpeg cover",
        ),
        (own, "CPE of windows of its own", "rare_syntax covers"),
        (tns, "TNS data", "rare_syntax covers"),
    ] {
        if n == 0 {
            eprintln!("this ffmpeg wrote no {what}: {who} it");
        }
    }
    let (asc, aus) = damaged.unwrap();
    let (ok, bad) = damage(&asc, &aus, 3000, 4);
    println!("4.0 at 48 kHz: 3000 damaged AUs, {ok} decoded, {bad} errors");
    // PNS
    let f = fixtures().join(format!("quad-pns-{}.m4a", std::process::id()));
    let tones = quad(&f, 48000, 3, true, &["-b:a", "128k"]);
    let (_, aus, got, seen, ff) = quad_decode(&f);
    let s = snrs(&ff, &got, 4);
    println!(
        "4.0 with PNS: {} packets, SNR {s:.1?} dB (noise apart); {seen:?}",
        aus.len()
    );
    assert_eq!(got.len(), ff.len(), "PNS");
    if seen.noise == 0 {
        eprintln!("4.0 with PNS: this ffmpeg wrote no noise bands: rare_syntax covers them");
    }
    loudest(&got, 48000, &tones);
}

/// An AU that ends before its last elements leaves their planes silent for that frame (not the last frame's samples)
/// and the rest as decoded whole; an LFE where the configuration has an SCE, or the reverse (4.0 and 5.1 as some
/// encoders write them, which ffmpeg decodes), decodes as the configuration's own element; elements not of the
/// configuration (one channel where a pair belongs, one too many, a CCE or PCE) are an error for that AU only; an AU
/// of END alone is silence.
#[test]
fn missing_and_foreign_elements() {
    let parts = parts();
    let full = join(&parts, CONFIGS[1].1);
    let mut a = Aac::new(&asc(4)).unwrap();
    let all = decode(&mut a, &full);
    let k = 40; // an even frame: no DSE
    // up to frame k − 1, then frame k without S
    let mut b = Aac::new(&asc(4)).unwrap();
    decode(&mut b, &full[..k]);
    let short = &join(&parts, &CONFIGS[1].1[..2])[k];
    let got = b.decode(short).unwrap().to_vec();
    let want = &all[k * 4096..][..4096];
    for p in 0..4 {
        let (g, w) = (
            got.iter().skip(p).step_by(4),
            want.iter().skip(p).step_by(4),
        );
        if p == 3 {
            assert!(g.into_iter().all(|&x| x == 0.0), "plane 3 not silent");
            assert!(w.into_iter().any(|&x| x != 0.0));
        } else {
            assert!(
                g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
                "plane {p}"
            );
        }
    }
    // SCE 1 coded as an LFE in 4.0, the LFE as SCE 1 in 5.1: the same planes as with the configuration's own element
    let swaps: [(u8, &[(usize, u8, u32)], &[(usize, u8, u32)]); 2] = [
        (
            4,
            &[(C, SCE, 0), (P0, CPE, 0), (L, LFE, 0)],
            &[(C, SCE, 0), (P0, CPE, 0), (L, SCE, 1)],
        ),
        (
            6,
            &[(C, SCE, 0), (P0, CPE, 0), (P1, CPE, 1), (L, SCE, 1)],
            CONFIGS[3].1,
        ),
    ];
    for (cc, swapped, own) in swaps {
        let got = decode(&mut Aac::new(&asc(cc)).unwrap(), &join(&parts, swapped));
        let want = decode(&mut Aac::new(&asc(cc)).unwrap(), &join(&parts, own));
        assert_eq!(got.len(), want.len(), "configuration {cc}");
        assert!(
            got.iter()
                .zip(&want)
                .all(|(x, y)| x.to_bits() == y.to_bits()),
            "configuration {cc}"
        );
        let ch = channels(cc as u16).unwrap() as usize;
        assert!(power(&got, ch, 3, 100.0) > 100.0 * power(&got, ch, 3, 300.0));
    }
    // a frame of END alone; then foreign element sets, each refused, the stream going on after them
    let end = b.decode(&[0xe0]).unwrap();
    assert!(end.len() == 4096 && end.iter().all(|&x| x == 0.0));
    let (bad, unsupported) = (io::ErrorKind::InvalidData, io::ErrorKind::Unsupported);
    let foreign: [(&str, Vec<u8>, io::ErrorKind); 4] = [
        (
            "an SCE for the CPE",
            join(&parts, &[(C, SCE, 0), (C, SCE, 1)])[k].clone(),
            bad,
        ),
        (
            "a fourth element",
            join(&parts, &[CONFIGS[1].1, &[(S, SCE, 2)]].concat())[k].clone(),
            bad,
        ),
        (
            "a CCE",
            {
                let mut w = Bw::default();
                w.put(2 << 4, 7);
                w.put(0, 16);
                w.end()
            },
            unsupported,
        ),
        (
            "a PCE after the SCE",
            {
                let mut w = Bw::default();
                w.copy(&full[k], 0, parts[C].0.bits[k]);
                w.put(5 << 4, 7);
                w.put(0, 16);
                w.end()
            },
            unsupported,
        ),
    ];
    for (what, au, kind) in &foreign {
        let e = b.decode(au).unwrap_err();
        println!("{what}: {e} ({:?})", e.kind());
        assert_eq!(e.kind(), *kind, "{what}");
        assert_eq!(b.decode(&full[k + 1]).unwrap().len(), 4096, "after {what}");
    }
}

/// An SCE's or CPE's channel at 48 kHz, from global_gain (100) to its long window's ics_info: reserved bit, ONLY_LONG,
/// window shape, `max_sfb`, no prediction.
fn long(w: &mut Bw, max_sfb: u32) {
    w.put(100, 8);
    w.put(0, 4);
    w.put(max_sfb, 6);
    w.put(0, 1);
}

/// One band of book 1 after the ics_info: its section, scalefactor 100 (global_gain's), `flags` (pulse, TNS, gain
/// control), 4 coefficients of 0.
fn band(w: &mut Bw, flags: u32) {
    w.put(1 << 5 | 1, 4 + 5);
    w.code(huff::SCF[60]);
    w.put(flags, 3);
    w.code(huff::CB[1][40]);
}

/// Hand-made AUs at the parser's edges (configuration 4): a FIL whose escaped count is 0 (14 bytes) and an SCE of no
/// bands decode (its refusals: `refused_element_keeps_the_others`).
#[test]
fn crafted_elements() {
    let mut a = Aac::new(&asc(4)).unwrap();
    let mut w = Bw::default();
    w.put(6 << 4 | 15, 7);
    w.put(0, 8);
    for _ in 0..14 {
        w.put(0xa5, 8);
    }
    assert!(a.decode(&w.end()).unwrap().iter().all(|&x| x == 0.0));
    let mut w = Bw::default();
    w.put(0, 3 + 4);
    long(&mut w, 0);
    w.put(0, 3);
    assert!(a.decode(&w.end()).is_ok(), "no bands");
}

/// Every element the splitter refuses where the stock decoder would refuse it, or panic, comes last in an access unit
/// of configuration 4 (after frame k's SCE and CPE, the M/S one after its SCE): the AU is refused as malformed, by the
/// case's own check (its text), before any element decodes, and the decoder goes on exactly as one that never saw it
/// (no element a frame ahead). Each element is otherwise well formed, so without its check it would reach a stock
/// decoder.
#[test]
fn refused_element_keeps_the_others() {
    let parts = parts();
    let full = join(&parts, CONFIGS[1].1);
    let k = 40; // an even frame: no DSE
    let mut sp = vec![];
    spans(&full[k], LAYOUTS[1], bands(3), &mut sp).unwrap();
    let mut good = Aac::new(&asc(4)).unwrap();
    decode(&mut good, &full[..k]);
    let want = decode(&mut good, &full[k + 1..k + 5]);
    // what, the refusal's text, a CPE (after the SCE) or an SCE (tag 1, after the CPE), the element past id and tag
    let cases: [(&str, &str, bool, fn(&mut Bw)); 14] = [
        ("ics_reserved_bit", "AAC ics_reserved_bit set", false, |w| {
            w.put(100, 8);
            w.put(8, 4);
            w.put(1, 6);
            w.put(0, 1);
            band(w, 0);
        }),
        ("prediction", "AAC prediction (not AAC-LC)", false, |w| {
            w.put(100, 8);
            w.put(0, 4);
            w.put(1, 6);
            w.put(1, 1);
            band(w, 0);
        }),
        (
            "max_sfb past the bands (a stock decoder's panic)",
            "AAC max_sfb past the scalefactor bands",
            false,
            |w| {
                long(w, 50);
                w.put(0, 4);
                w.put(31, 5);
                w.put(19, 5);
                w.put(0, 3);
            },
        ),
        ("reserved book 12", "AAC reserved codebook", false, |w| {
            long(w, 1);
            w.put(12 << 5 | 1, 4 + 5);
            w.code(huff::SCF[60]);
            w.put(0, 3);
        }),
        (
            "a section past max_sfb",
            "AAC section past max_sfb",
            false,
            |w| {
                long(w, 1);
                w.put(1 << 5 | 2, 4 + 5);
                w.code(huff::SCF[60]);
                w.put(0, 3);
                w.code(huff::CB[1][40]);
            },
        ),
        (
            "65 empty sections (a stock decoder's panic)",
            "AAC empty section",
            false,
            |w| {
                long(w, 1);
                for _ in 0..65 {
                    w.put(0, 4 + 5);
                }
                w.put(1, 4 + 5); // book 0, 1 band
                w.put(0, 3);
            },
        ),
        (
            "a scalefactor below 0",
            "AAC scalefactor out of range",
            false,
            |w| {
                long(w, 2);
                w.put(1 << 5 | 2, 4 + 5);
                w.code(huff::SCF[0]); // 100 − 60
                w.code(huff::SCF[0]); // − 60
                w.put(0, 3);
                w.code(huff::CB[1][40]);
                w.code(huff::CB[1][40]);
            },
        ),
        (
            "a noise position below 0",
            "AAC scalefactor out of range",
            false,
            |w| {
                long(w, 1);
                w.put(13 << 5 | 1, 4 + 5);
                w.put(0, 9); // 100 + 10 + 0 − 256
                w.put(0, 3);
            },
        ),
        (
            "an intensity position past 255",
            "AAC scalefactor out of range",
            false,
            |w| {
                long(w, 2);
                w.put(15 << 5 | 2, 4 + 5);
                w.code(huff::SCF[120]); // 155 + 60
                w.code(huff::SCF[120]); // + 60
                w.put(0, 3);
            },
        ),
        (
            "pulse data in short windows",
            "AAC pulse data in short windows",
            false,
            |w| {
                w.put(100, 8);
                w.put(4, 4); // EIGHT_SHORT
                w.put(1, 4); // max_sfb
                w.put(0x7f, 7); // one group
                w.put(1 << 3 | 1, 4 + 3);
                w.code(huff::SCF[60]);
                w.put(1, 1);
                w.put(0, 2 + 6); // 1 pulse from band 0
                w.put(1, 5 + 4); // offset 0, amplitude 1
                w.put(0, 2);
                for _ in 0..8 {
                    w.code(huff::CB[1][40]);
                }
            },
        ),
        ("a TNS order past 12", "AAC TNS order", false, |w| {
            long(w, 1);
            w.put(1 << 5 | 1, 4 + 5);
            w.code(huff::SCF[60]);
            w.put(1, 2); // no pulse, TNS
            w.put(1, 2); // 1 filter
            w.put(0, 1); // coef_res
            w.put(1, 6);
            w.put(13, 5);
            w.put(0, 2); // direction, compress
            w.put(0, 13 * 3 - 20);
            w.put(0, 20);
            w.put(0, 1); // no gain control
            w.code(huff::CB[1][40]);
        }),
        (
            "gain control",
            "AAC gain control (not AAC-LC)",
            false,
            |w| {
                long(w, 1);
                band(w, 1);
            },
        ),
        ("ms_mask_present 3", "AAC ms_mask_present 3", true, |w| {
            w.put(1, 1); // common window
            w.put(0, 4);
            w.put(1, 6);
            w.put(0, 1);
            w.put(3, 2);
            for _ in 0..2 {
                w.put(100, 8);
                band(w, 0);
            }
        }),
        ("an escape past 8191", "AAC escape past 8191", false, |w| {
            long(w, 1);
            w.put(11 << 5 | 1, 4 + 5);
            w.code(huff::SCF[60]);
            w.put(0, 3);
            // (16, 0): y's sign, its escape (9 ones, a zero, 13 bits); then (0, 0)
            w.code(huff::CB[11][16 * 17]);
            w.put(0, 1);
            w.put(0x1ff << 1, 10);
            w.put(0, 13);
            w.code(huff::CB[11][0]);
        }),
    ];
    for (what, text, cpe, el) in cases {
        let mut w = Bw::default();
        w.copy(&full[k], 0, sp[!cpe as usize].1);
        w.put(if cpe { 1 << 4 } else { 1 }, 3 + 4); // CPE tag 0, or SCE tag 1
        el(&mut w);
        let mut a = Aac::new(&asc(4)).unwrap();
        decode(&mut a, &full[..k]);
        let e = a.decode(&w.end()).unwrap_err();
        let got = decode(&mut a, &full[k + 1..k + 5]);
        for p in 0..4 {
            let (g, w) = (
                got.iter().skip(p).step_by(4),
                want.iter().skip(p).step_by(4),
            );
            assert!(
                g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
                "{what}: plane {p}"
            );
        }
        println!("{what}: {e}");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{what}: {e}");
        assert_eq!(e.to_string(), text, "{what}");
    }
}

/// What `Aac::new` refuses from the ASC alone, 48 kHz each. More than two channels are taken of AAC-LC at a standard
/// rate only (`Split::new`): HE-AAC (object type 5) and HE-AAC v2 (29), 960-sample frames and an explicit rate, each
/// configuration 4 by `asc_info`; a reserved configuration (9); 0, whose layout a program config element gives
/// (symphonia's words).
#[test]
fn new_refuses_from_the_asc() {
    let lc = "AAC of more than two channels: AAC-LC at a standard rate only";
    let ascs: [(&str, &[u8], u16, &str); 6] = [
        ("HE-AAC", &[0x29, 0xa0], 4, lc),
        ("HE-AAC v2", &[0xe9, 0xa0], 4, lc),
        ("960-sample frames", &[0x11, 0xa4], 4, lc),
        (
            "48 kHz as an explicit rate",
            &[0x17, 0x80, 0x5d, 0xc0, 0x20],
            4,
            lc,
        ),
        ("reserved", &asc(9), 9, "AAC channel configuration 9"),
        (
            "a PCE",
            &asc(0),
            0,
            "unsupported feature: aac: program config element",
        ),
    ];
    for (what, asc, cc, text) in ascs {
        assert_eq!(asc_info(asc).unwrap(), (48000, cc), "{what}");
        let e = Aac::new(asc)
            .err()
            .unwrap_or_else(|| panic!("{what}: taken"));
        assert_eq!(e.kind(), io::ErrorKind::Other, "{what}");
        assert_eq!(e.to_string(), text, "{what}");
    }
}

/// Values at the edges of what the parser takes, which the stock decoder takes too: normal, noise and intensity
/// scalefactors of 0 and of 255, book 11's escapes of no ones (16) and of eight (8191). Each in an SCE before frame
/// k's CPE (configuration 3): every plane is bit-exact with its element decoded alone, and the parser met what the
/// case has (counted exactly).
#[test]
fn edge_values_decode() {
    let parts = parts();
    let (k, p0) = (40, &parts[P0].0);
    // what, the SCE after its id and tag, its noise channels, intensity bands and escapes
    let cases: [(&str, fn(&mut Bw), [usize; 3]); 5] = [
        (
            "no bands",
            |w| {
                long(w, 0);
                w.put(0, 3);
            },
            [0, 0, 0],
        ),
        (
            "normal scalefactors of 0 and 255",
            |w| {
                long(w, 7);
                w.put(1 << 5 | 7, 4 + 5);
                for d in [0, 20, 120, 120, 120, 120, 75] {
                    w.code(huff::SCF[d]); // 100 − 60, − 40: 0; + 60 … 240, + 15: 255
                }
                w.put(0, 3);
                for b in 0..7 {
                    w.code(huff::CB[1][if b == 2 { 41 } else { 40 }]);
                }
            },
            [0, 0, 0],
        ),
        (
            "noise positions of 0 and 255",
            |w| {
                long(w, 6);
                w.put(13 << 5 | 6, 4 + 5);
                w.put(146, 9); // 100 + 10 + 146 − 256: 0
                for d in [120, 120, 120, 120, 75] {
                    w.code(huff::SCF[d]); // + 60 … 240, + 15: 255
                }
                w.put(0, 3);
            },
            [1, 0, 0],
        ),
        (
            "intensity positions of 0 and 255",
            |w| {
                long(w, 8);
                w.put(15 << 5 | 8, 4 + 5);
                for d in [0, 0, 25, 120, 120, 120, 120, 75] {
                    w.code(huff::SCF[d]); // 155 − 60, − 60, − 35: 0; + 60 … 240, + 15: 255
                }
                w.put(0, 3);
            },
            [0, 8, 0],
        ),
        (
            "escapes of 16 and 8191",
            |w| {
                long(w, 1);
                w.put(11 << 5 | 1, 4 + 5);
                w.code(huff::SCF[60]);
                w.put(0, 3);
                // (16, 16), two signs; y's escape: no ones, a zero, 4 bits; z's: 8 ones, a zero, 12 bits; (0, 0)
                w.code(huff::CB[11][16 * 17 + 16]);
                w.put(1, 2);
                w.put(0, 1 + 4);
                w.put(0x1fe, 8 + 1);
                w.put(0xfff, 12);
                w.code(huff::CB[11][0]);
            },
            [0, 0, 2],
        ),
    ];
    let lr = decode(&mut Aac::new(&p0.asc).unwrap(), &vec![p0.aus[k].clone(); 2]);
    let mut base = None;
    for (what, el, n) in cases {
        let (sce, len) = bits(|w| {
            w.put(0, 3 + 4); // SCE, tag 0
            el(w);
        });
        let (mut j, mut a) = (Bw::default(), Bw::default());
        j.copy(&sce, 0, len);
        j.copy(&p0.aus[k], 0, p0.bits[k]); // the CPE, its id and tag
        a.copy(&sce, 0, len);
        let mut d = Aac::new(&asc(3)).unwrap();
        SEEN.take();
        let au = j.end();
        let mut got = vec![];
        for _ in 0..2 {
            got.extend_from_slice(d.decode(&au).unwrap_or_else(|e| panic!("{what}: {e}")));
        }
        let seen = SEEN.take();
        // the CPE's own (the case of no bands has none of its own)
        let base = *base.get_or_insert([seen.noise, seen.intensity, seen.esc]);
        let n = [0, 1, 2].map(|i| base[i] + 2 * n[i]);
        assert_eq!(
            [seen.noise, seen.intensity, seen.esc],
            n,
            "{what}: {seen:?}"
        );
        let c = decode(&mut Aac::new(&[0x11, 0x88]).unwrap(), &vec![a.end(); 2]);
        // configuration 3: the CPE's L and R, the SCE
        for (p, (want, k, ch)) in [(&lr, 0, 2), (&lr, 1, 2), (&c, 0, 1)]
            .into_iter()
            .enumerate()
        {
            let (g, w) = (
                got.iter().skip(p).step_by(3),
                want.iter().skip(k).step_by(ch),
            );
            assert_eq!(got.len() / 3, want.len() / ch, "{what}");
            assert!(
                g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
                "{what}: plane {p}"
            );
        }
    }
}

/// `reset` forgets every element's overlap: decoding on after it gives what a new decoder gives, plane by plane
/// (configurations 4 and 7: SCEs, CPEs and the LFE).
#[test]
fn reset_forgets_every_element() {
    let parts = parts();
    for &(cc, els, planes) in [&CONFIGS[1], &CONFIGS[4]] {
        let (aus, ch) = (join(&parts, els), planes.len());
        let mut a = Aac::new(&asc(cc)).unwrap();
        decode(&mut a, &aus[..30]);
        a.reset();
        let got = decode(&mut a, &aus[50..60]);
        let want = decode(&mut Aac::new(&asc(cc)).unwrap(), &aus[50..60]);
        for p in 0..ch {
            let (g, w) = (
                got.iter().skip(p).step_by(ch),
                want.iter().skip(p).step_by(ch),
            );
            assert!(
                g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
                "configuration {cc} plane {p}"
            );
        }
    }
}

/// One channel's individual_channel_stream at 48 kHz, a long window: bands of book 1, noise (the first position in
/// 9 bits, the next as a code), intensity, book 1; pulse data; TNS data; `q`: the first quad's value.
fn rare_ics(w: &mut Bw, q: usize) {
    w.put(100, 8); // global_gain
    w.put(0, 4); // reserved bit, ONLY_LONG, window shape
    w.put(5, 6); // max_sfb
    w.put(0, 1); // no prediction
    for (c, n) in [(1, 1), (13, 2), (15, 1), (1, 1)] {
        w.put(c << 5 | n, 4 + 5);
    }
    w.code(huff::SCF[60]); // 100
    w.put(246, 9); // noise: 100 + 10 + 246 − 256
    w.code(huff::SCF[62]); // + 2
    w.code(huff::SCF[58]); // intensity: 155 − 2
    w.code(huff::SCF[61]); // 101
    // pulse data: 2 pulses from band 0, offsets 1 and 2, amplitudes 3 and 5
    w.put(1, 1);
    w.put(1, 2);
    w.put(0, 6);
    w.put(1 << 4 | 3, 9);
    w.put(2 << 4 | 5, 9);
    // TNS data: 1 filter of 4-bit coefficients over 48 bands, order 2, upwards, uncompressed
    w.put(1, 1);
    w.put(1, 2);
    w.put(1, 1);
    w.put(48, 6);
    w.put(2, 5);
    w.put(0, 2);
    w.put(3 << 4 | 13, 8);
    w.put(0, 1); // no gain control
    w.code(huff::CB[1][q]); // band 0: 4 coefficients
    w.code(huff::CB[1][67]); // band 4
}

/// The window groups of the hand-made short windows (`rare_syntax`, `ms_au`): 1, 3, 2, 1 and 1 windows
/// (scale_factor_grouping 0110100).
const GROUPS: [u32; 5] = [1, 3, 2, 1, 1];

/// The sections of each of `GROUPS` (book, bands) in `rare_syntax`'s short windows: books 1, 5, 7 and 0.
const SECTIONS: [&[(u32, u32)]; 5] = [
    &[(1, 2), (5, 2)],
    &[(7, 1), (0, 1), (1, 2)],
    &[(0, 4)],
    &[(5, 4)],
    &[(7, 2), (1, 2)],
];

/// A TNS filter of `ics_data`: window, coef_res, length, order, coef_compress.
type Tns = (u32, u32, u32, u32, u32);

/// The sections of each window group (book, bands).
type Secs<'a> = &'a [&'a [(u32, u32)]];

/// One channel of a common-window CPE at 48 kHz after the ics_info, its bands each of 4 coefficients a window: in eight
/// short windows if `short`, else a long one; sections `secs` (book, bands: 0, 1, 5, 7 or intensity, 14 or 15) of the
/// window groups of `glen` windows, a scalefactor (or intensity position) per band not of book 0, no pulse data, TNS
/// on the short windows of `tns` (coefficients of 2, 3 or 4 bits), spectral values and signs from `seed`.
fn ics_data(
    w: &mut Bw,
    short: bool,
    secs: Secs,
    glen: &[u32],
    tns: Option<&[Tns]>,
    seed: &mut u32,
) {
    let mut rnd = |m: u32| {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (*seed >> 8) % m
    };
    let sb = if short { 3 } else { 5 };
    w.put(100, 8); // global_gain
    for g in secs {
        for &(c, n) in *g {
            w.put(c << sb | n, 4 + sb);
        }
    }
    for g in secs {
        for _ in g.iter().filter(|s| s.0 != 0).flat_map(|s| 0..s.1) {
            w.code(huff::SCF[59 + rnd(3) as usize]);
        }
    }
    w.put(0, 1); // no pulse data
    if let Some(tns) = tns {
        assert!(short);
        w.put(1, 1); // TNS data: n_filt in 1 bit per window, length in 4, order in 3
        for win in 0..8 {
            let Some(&(_, res, len, order, compress)) = tns.iter().find(|t| t.0 == win) else {
                w.put(0, 1);
                continue;
            };
            w.put(1, 1);
            w.put(res, 1);
            w.put(len, 4);
            w.put(order, 3);
            if order > 0 {
                w.put(win & 1, 1); // direction
                w.put(compress, 1);
                for _ in 0..order {
                    let b = 3 + res - compress;
                    w.put(rnd(1 << b), b);
                }
            }
        }
    } else {
        w.put(0, 1);
    }
    w.put(0, 1); // no gain control
    for (g, &gl) in secs.iter().zip(glen) {
        for &(c, n) in g.iter().filter(|s| matches!(s.0, 1 | 5 | 7)) {
            // n bands of 4 coefficients a window, gl windows: quads (book 1) or pairs
            for _ in 0..n * gl * if c == 1 { 1 } else { 2 } {
                let v = rnd(huff::CB[c as usize].len() as u32);
                w.code(huff::CB[c as usize][v as usize]);
                if c == 7 {
                    // unsigned pairs (8y + z): a sign for each value not 0
                    let signs = (v / 8 != 0) as u32 + (v % 8 != 0) as u32;
                    w.put(rnd(1 << signs), signs);
                }
            }
        }
    }
}

/// Syntax the workspace encoder never writes, in configuration 5 (no ffmpeg needed): an SCE with noise bands, an
/// intensity band, pulse and TNS data, then a DSE whose count is escaped and not byte-aligned, then a CPE whose two
/// channels have windows of their own, then a CPE in grouped eight short windows (one ics_info) with M/S chosen per
/// group and band and TNS in several windows. Each plane is bit-exact with its element decoded alone by a 1- or
/// 2-channel decoder, so the parser found each element's end; the features met are counted exactly.
#[test]
fn rare_syntax() {
    let qs = [40, 41, 67, 13, 50, 31, 80, 0];
    let tns: [&[Tns]; 2] = [
        &[
            (0, 1, 12, 3, 0),
            (2, 0, 13, 2, 1),
            (3, 1, 14, 0, 0),
            (7, 0, 15, 7, 0),
        ],
        &[
            (1, 1, 12, 5, 1),
            (4, 0, 15, 1, 0),
            (5, 1, 11, 7, 0),
            (6, 0, 14, 4, 1),
        ],
    ];
    let (mut joined, mut sce, mut cpe, mut short) = (vec![], vec![], vec![], vec![]);
    for k in 0..qs.len() {
        let (q0, q1, q2) = (qs[k], qs[(k + 3) % 8], qs[(k + 5) % 8]);
        let (mut j, mut s, mut c, mut h) =
            (Bw::default(), Bw::default(), Bw::default(), Bw::default());
        for w in [&mut j, &mut s] {
            w.put(0, 3 + 4);
            rare_ics(w, q0);
        }
        // DSE, tag 2, not aligned, 255 + 3 bytes
        j.put(4 << 5 | 2 << 1, 8);
        j.put(255, 8);
        j.put(3, 8);
        for i in 0..258 {
            j.put(i * 37 & 255, 8);
        }
        for w in [&mut j, &mut c] {
            w.put(1 << 5, 8); // CPE, tag 0, no common window
            rare_ics(w, q1);
            rare_ics(w, q2);
        }
        for w in [&mut j, &mut h] {
            w.put(1 << 5 | 1 << 1 | 1, 8); // CPE, tag 1, common window
            w.put(4, 4); // reserved bit, EIGHT_SHORT, window shape
            w.put(4, 4); // max_sfb
            w.put(0b0110100, 7);
            w.put(1, 2); // ms_mask_present: a bit per group and band
            w.put((0x96a5b ^ k as u32 * 0x1234) & 0xf_ffff, 5 * 4);
            let mut seed = k as u32;
            ics_data(w, true, &SECTIONS, &GROUPS, Some(tns[0]), &mut seed);
            ics_data(w, true, &SECTIONS, &GROUPS, Some(tns[1]), &mut seed);
        }
        joined.push(j.end());
        sce.push(s.end());
        cpe.push(c.end());
        short.push(h.end());
    }
    SEEN.take();
    let got = decode(&mut Aac::new(&asc(5)).unwrap(), &joined);
    let seen = SEEN.take();
    let n = qs.len();
    let Seen {
        ms,
        own_windows,
        intensity,
        noise,
        pulse,
        tns,
        tns_short,
        dse_esc,
        ..
    } = seen;
    assert_eq!(
        [
            ms,
            own_windows,
            intensity,
            noise,
            pulse,
            tns,
            tns_short,
            dse_esc
        ],
        [n, n, 3 * n, 3 * n, 3 * n, 5 * n, 2 * n, n],
        "{seen:?}"
    );
    let c = decode(&mut Aac::new(&[0x11, 0x88]).unwrap(), &sce);
    let lr = decode(&mut Aac::new(&[0x11, 0x90]).unwrap(), &cpe);
    let sh = decode(&mut Aac::new(&[0x11, 0x90]).unwrap(), &short);
    // configuration 5: CPE 0's L and R, SCE, CPE 1's L and R
    let planes = [
        (&lr, 0, 2),
        (&lr, 1, 2),
        (&c, 0, 1),
        (&sh, 0, 2),
        (&sh, 1, 2),
    ];
    for (p, (want, k, ch)) in planes.into_iter().enumerate() {
        let (g, w) = (
            got.iter().skip(p).step_by(5),
            want.iter().skip(k).step_by(ch),
        );
        assert!(
            g.zip(w).all(|(x, y)| x.to_bits() == y.to_bits()),
            "plane {p}"
        );
        assert!(
            got.iter().skip(p).step_by(5).any(|&x| x != 0.0),
            "plane {p} silent"
        );
    }
}

/// `ms_au`'s sections (book, bands), left and right: in a long window (max_sfb 8) the left of books 1 (four bands), 5
/// and 7 (two each), the right of books 1, 15, 14 and 1 (two each).
const MS_LONG: [[&[(u32, u32)]; 1]; 2] = [
    [&[(1, 4), (5, 2), (7, 2)]],
    [&[(1, 2), (15, 2), (14, 2), (1, 2)]],
];

/// … in eight short windows (`GROUPS`, max_sfb 4): the left of books 1, 5 and 7 throughout; the right's intensity
/// bands of both books among bands of book 1, a group of intensity alone, one of books 1 and 5 alone, one with bands
/// of book 0.
const MS_SHORT: [[&[(u32, u32)]; 5]; 2] = [
    [
        &[(1, 2), (5, 2)],
        &[(7, 4)],
        &[(1, 4)],
        &[(5, 1), (7, 3)],
        &[(1, 4)],
    ],
    [
        &[(15, 1), (1, 1), (14, 2)],
        &[(1, 1), (14, 1), (15, 2)],
        &[(15, 4)],
        &[(1, 2), (5, 2)],
        &[(14, 2), (0, 2)],
    ],
];

/// An AU of configuration 4 (silent SCEs around a CPE: C, the pair, S, as the X5 writes 4.0) and the same CPE alone:
/// a common window at 48 kHz, eight short ones if `short`, else a long one; ms_mask_present `msp`, `mask` its bits when
/// 1 (a bit per group and band, the first band's highest); `MS_LONG`'s or `MS_SHORT`'s sections, `swap` exchanging the
/// right's intensity books 14 and 15; spectral values from `seed`.
fn ms_au(short: bool, msp: u32, mask: u32, swap: bool, seed: &mut u32) -> (Vec<u8>, Vec<u8>) {
    let (secs, glen): ([Secs; 2], &[u32]) = if short {
        ([&MS_SHORT[0], &MS_SHORT[1]], &GROUPS)
    } else {
        ([&MS_LONG[0], &MS_LONG[1]], &[1])
    };
    let right: Vec<Vec<(u32, u32)>> = secs[1]
        .iter()
        .map(|g| {
            g.iter()
                .map(|&(c, n)| (if swap && c >= 14 { 29 - c } else { c }, n))
                .collect()
        })
        .collect();
    let right: Vec<&[(u32, u32)]> = right.iter().map(|g| &g[..]).collect();
    let (cpe, n) = bits(|w| {
        w.put(1 << 5 | 1, 8); // CPE, tag 0, common window
        if short {
            w.put(4, 4); // reserved bit, EIGHT_SHORT, window shape
            w.put(4, 4); // max_sfb
            w.put(0b0110100, 7);
        } else {
            w.put(0, 4); // reserved bit, ONLY_LONG, window shape
            w.put(8, 6); // max_sfb
            w.put(0, 1); // no prediction
        }
        w.put(msp, 2);
        if msp == 1 {
            w.put(mask, if short { 5 * 4 } else { 8 });
        }
        ics_data(w, short, secs[0], glen, None, seed);
        ics_data(w, short, &right, glen, None, seed);
    });
    let (mut four, mut two) = (Bw::default(), Bw::default());
    for tag in 0..2 {
        four.put(tag, 3 + 4); // SCE: no bands
        long(&mut four, 0);
        four.put(0, 3);
        if tag == 0 {
            four.copy(&cpe, 0, n);
        }
    }
    two.copy(&cpe, 0, n);
    (four.end(), two.end())
}

/// The M/S mask over ordinary and intensity bands, in configuration 4 against ffmpeg's decode whatever its encoder
/// writes: a long window and grouped short ones under each ms_mask_present (`ms_au`). Per band (1), M/S applies to the
/// bands whose bit is set but intensity ones, and a set bit inverts an intensity band (ISO/IEC 14496-3, 4.6.8.2.3:
/// invert_intensity); on every band (2), it inverts none, as symphonia, FAAD2 and FDK AAC decode it: the same as every
/// bit set with books 14 and 15 exchanged (bit-exact, asserted), whose ffmpeg decode is the one compared there, as
/// ffmpeg inverts them all (8.1 and its source of December 2026 read 2 as every bit set). The pair is bit-exact with
/// the CPE decoded alone, the SCEs silent, the parser's counts exact; without ffmpeg only those run.
#[test]
fn mid_side_matches_ffmpeg() {
    const N: usize = 8;
    let cases = [
        (false, 0, 0),
        (false, 1, 0b1010_0110),
        (false, 2, 0),
        (true, 0, 0),
        // groups (1, 3, 2, 1, 1 windows): 1001 1101 0110 1010 1010
        (true, 1, 0x9d6aa),
        (true, 2, 0),
    ];
    for (short, msp, mask) in cases {
        let what = format!(
            "{}, ms_mask_present {msp}",
            if short {
                "short windows"
            } else {
                "long window"
            }
        );
        // and under M/S on every band, every bit set with books 14 and 15 exchanged: the same, as the standard has it
        let all = if short { 0xfffff } else { 0xff };
        let (mut four, mut two, mut same) = (vec![], vec![], vec![]);
        for k in 0..N {
            let (f, t) = ms_au(short, msp, mask, false, &mut (k as u32));
            four.push(f);
            two.push(t);
            same.push(ms_au(short, 1, all, true, &mut (k as u32)).0);
        }
        SEEN.take();
        let got = decode(&mut Aac::new(&asc(4)).unwrap(), &four);
        let seen = SEEN.take();
        let want = [
            N * (msp == 1) as usize,
            N * (msp == 1 && short) as usize,
            N * (msp == 2) as usize,
            N * if short { 12 } else { 4 },
        ];
        let met = [seen.ms, seen.ms_short, seen.ms_all, seen.intensity];
        assert_eq!(met, want, "{what}: {seen:?}");
        let alone = decode(&mut Aac::new(&[0x11, 0x90]).unwrap(), &two);
        for p in 0..4 {
            let mut plane = got.iter().skip(p).step_by(4);
            if p < 2 {
                let bit_exact = (plane.clone().zip(alone.iter().skip(p).step_by(2)))
                    .all(|(x, y)| x.to_bits() == y.to_bits());
                assert!(bit_exact, "{what}: plane {p}");
                assert!(plane.any(|&x| x != 0.0), "{what}: plane {p} silent");
            } else {
                assert!(plane.all(|&x| x == 0.0), "{what}: plane {p}");
            }
        }
        if msp == 2 {
            let e = decode(&mut Aac::new(&asc(4)).unwrap(), &same);
            let bit_exact = got.iter().zip(&e).all(|(x, y)| x.to_bits() == y.to_bits());
            assert!(
                bit_exact,
                "{what}: not as every bit set with books 14 and 15 exchanged"
            );
        }
        let ff = |aus: &[Vec<u8>]| {
            let f = fixtures().join(format!("ms-{}.aac", std::process::id()));
            write_adts(&f, aus, 4);
            let ff = ffmpeg(&[], &f);
            std::fs::remove_file(&f).unwrap();
            let ff = ff?;
            assert_eq!(ff.len(), got.len(), "{what}: ffmpeg's length");
            Some([snr(&ff, 0, &got, 0, 4), snr(&ff, 1, &got, 1, 4)])
        };
        let Some(s) = ff(if msp == 2 { &same } else { &four }) else {
            println!("{what}: the pair bit-exact, {seen:?}; no ffmpeg: not compared");
            continue;
        };
        if msp == 2 {
            let d = ff(&four).unwrap();
            println!(
                "{what}: against ffmpeg's decode of every bit set, books exchanged {s:.1?} dB; of the AUs as they \
                 are {d:.1?} dB"
            );
        } else {
            println!("{what}: against ffmpeg {s:.1?} dB");
        }
        assert!(s.iter().all(|&s| s > 120.0), "{what}");
    }
}
