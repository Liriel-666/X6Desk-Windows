//! AAC-LC of more than two channels (channel configurations 3–7) on symphonia's decoder, which takes one or two: each
//! access unit's channel elements (SCE, CPE, LFE) are found by parsing their syntax (ISO/IEC 14496-3, 4.4.2; the
//! spectral data skipped by its Huffman codes, FIL and DSE skipped, a PCE or CCE refused), and each one becomes an
//! access unit of its own (its bits, END, zeros to the byte) for a stock decoder of one or two channels. The planes
//! come out in ffmpeg's order: for configuration 4 (the X5's 360° audio) CPE.L, CPE.R, SCE 0, SCE 1, so W is plane 0.
//! Elements are matched by position and channel count (SCE and LFE alike), as symphonia's `set_pair` matches them
//! (tags unread; ffmpeg also takes an LFE for an SCE and the reverse, encoders' slips): those missing at an access
//! unit's end leave their planes silent, a pair where one channel belongs or the reverse is an error for that access
//! unit. The Huffman codes are the encoder's (`aacenc::huff`), as decode trees.

use crate::{aacenc::huff, bad};
use std::{io, sync::OnceLock};
use symphonia::{
    core::{
        audio::{AudioBufferRef, Signal},
        codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder, DecoderOptions},
        formats::Packet,
    },
    default::codecs::AacDecoder,
};

#[cfg(test)]
pub(crate) mod tests;

/// Counts a syntax feature the parser met (once, or `n` times), or keeps the largest of a value, in tests only (which
/// ones a test stream exercised).
macro_rules! seen {
    ($f:ident) => {
        #[cfg(test)]
        tests::SEEN.with_borrow_mut(|s| s.$f += 1)
    };
    ($f:ident += $n:expr) => {
        #[cfg(test)]
        tests::SEEN.with_borrow_mut(|s| s.$f += $n)
    };
    ($f:ident max $v:expr) => {
        #[cfg(test)]
        tests::SEEN.with_borrow_mut(|s| s.$f = s.$f.max($v))
    };
}

const SCE: u8 = 0;
const CPE: u8 = 1;
const LFE: u8 = 3;

/// Configurations 3–7: their elements in bitstream order (ISO/IEC 14496-3, Table 1.19) and the planes each fills, in
/// the order of ffmpeg 8.1's decode: 3.0, 4.0, 5.0(back), 5.1(back) and, for 7, 7.1 (FL FR FC LFE BL BR SL SR: the
/// pairs front, side, back).
const LAYOUTS: [&[(u8, [u8; 2])]; 5] = [
    &[(SCE, [2, 0]), (CPE, [0, 1])],
    &[(SCE, [2, 0]), (CPE, [0, 1]), (SCE, [3, 0])],
    &[(SCE, [2, 0]), (CPE, [0, 1]), (CPE, [3, 4])],
    &[(SCE, [2, 0]), (CPE, [0, 1]), (CPE, [4, 5]), (LFE, [3, 0])],
    &[
        (SCE, [2, 0]),
        (CPE, [0, 1]),
        (CPE, [6, 7]),
        (CPE, [4, 5]),
        (LFE, [3, 0]),
    ],
];

/// The planes of channel configuration `cc` (3–7, 7 having 8), from its layout.
pub(crate) fn channels(cc: u16) -> Option<u16> {
    let layout = LAYOUTS.get((cc as usize).wrapping_sub(3))?;
    Some(layout.iter().map(|e| 1 + (e.0 == CPE) as u16).sum())
}

/// Scalefactor band offsets of long and short windows by sampling-frequency index (ISO/IEC 14496-3's swb_offset
/// tables, as ffmpeg's and symphonia's decoders have them).
fn bands(sfi: u8) -> (&'static [u16], &'static [u16]) {
    const L96: [u16; 42] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 96, 108, 120, 132,
        144, 156, 172, 188, 212, 240, 276, 320, 384, 448, 512, 576, 640, 704, 768, 832, 896, 960,
        1024,
    ];
    const L64: [u16; 48] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 100, 112, 124,
        140, 156, 172, 192, 216, 240, 268, 304, 344, 384, 424, 464, 504, 544, 584, 624, 664, 704,
        744, 784, 824, 864, 904, 944, 984, 1024,
    ];
    const L48: [u16; 50] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144,
        160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640,
        672, 704, 736, 768, 800, 832, 864, 896, 928, 1024,
    ];
    const L32: [u16; 52] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144,
        160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640,
        672, 704, 736, 768, 800, 832, 864, 896, 928, 960, 992, 1024,
    ];
    const L24: [u16; 48] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124,
        136, 148, 160, 172, 188, 204, 220, 240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552,
        600, 652, 704, 768, 832, 896, 960, 1024,
    ];
    const L16: [u16; 44] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 100, 112, 124, 136, 148, 160, 172, 184, 196,
        212, 228, 244, 260, 280, 300, 320, 344, 368, 396, 424, 456, 492, 532, 572, 616, 664, 716,
        772, 832, 896, 960, 1024,
    ];
    const L8: [u16; 41] = [
        0, 12, 24, 36, 48, 60, 72, 84, 96, 108, 120, 132, 144, 156, 172, 188, 204, 220, 236, 252,
        268, 288, 308, 328, 348, 372, 396, 420, 448, 476, 508, 544, 580, 620, 664, 712, 764, 820,
        880, 944, 1024,
    ];
    const S64: [u16; 13] = [0, 4, 8, 12, 16, 20, 24, 32, 40, 48, 64, 92, 128];
    const S48: [u16; 15] = [0, 4, 8, 12, 16, 20, 28, 36, 44, 56, 68, 80, 96, 112, 128];
    const S24: [u16; 16] = [
        0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128,
    ];
    const S16: [u16; 16] = [
        0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 60, 72, 88, 108, 128,
    ];
    const S8: [u16; 16] = [
        0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 60, 72, 88, 108, 128,
    ];
    match sfi {
        0 | 1 => (&L96, &S64),
        2 => (&L64, &S64),
        3 | 4 => (&L48, &S48),
        5 => (&L32, &S48),
        6 | 7 => (&L24, &S24),
        8..=10 => (&L16, &S16),
        _ => (&L8, &S8),
    }
}

const LEAF: u16 = 0x8000;

/// A prefix code as a binary tree: node i's children for a 0 and a 1 bit, `LEAF | value` at a leaf.
struct Tree(Vec<[u16; 2]>);

impl Tree {
    /// From `length << 24 | codeword` per value (`aacenc::huff`'s form); None unless prefix-free and complete.
    fn new(codes: &[u32]) -> Option<Tree> {
        let mut t = vec![[0u16; 2]];
        for (v, &e) in codes.iter().enumerate() {
            let (len, code) = (e >> 24, e & 0xff_ffff);
            if !(1..=24).contains(&len) {
                return None;
            }
            let mut i = 0;
            for k in (0..len).rev() {
                let b = (code >> k & 1) as usize;
                let c = t[i][b];
                if k == 0 {
                    // the root is no one's child: 0 is a free branch
                    if c != 0 {
                        return None;
                    }
                    t[i][b] = LEAF | v as u16;
                } else if c == 0 {
                    t.push([0; 2]);
                    t[i][b] = (t.len() - 1) as u16;
                    i = t.len() - 1;
                } else if c & LEAF != 0 {
                    return None;
                } else {
                    i = c as usize;
                }
            }
        }
        t.iter().all(|c| c[0] != 0 && c[1] != 0).then_some(Tree(t))
    }
}

/// The scalefactor book at 0, spectral books 1–11 at their numbers.
fn trees() -> &'static [Tree; 12] {
    static T: OnceLock<[Tree; 12]> = OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|k| {
            Tree::new(if k == 0 { &huff::SCF } else { huff::CB[k] })
                .expect("aacenc's books are complete prefix codes")
        })
    })
}

/// The 32 bits of `b` from bit `p` on, zeros past its end.
fn peek(b: &[u8], p: usize) -> u32 {
    let i = p >> 3;
    let w = (0..5).fold(0u64, |w, k| w << 8 | *b.get(i + k).unwrap_or(&0) as u64);
    (w >> (8 - (p & 7))) as u32
}

/// MSB-first reader of one access unit up to bit `n`: every read is bounds-checked.
struct Rd<'a> {
    b: &'a [u8],
    p: usize,
    n: usize,
}

impl Rd<'_> {
    fn skip(&mut self, k: usize) -> io::Result<()> {
        if k > self.n - self.p {
            return Err(bad("AAC element past the access unit's end"));
        }
        self.p += k;
        Ok(())
    }

    /// `k` ≤ 32 bits.
    fn u(&mut self, k: u32) -> io::Result<u32> {
        let v = peek(self.b, self.p).checked_shr(32 - k).unwrap_or(0);
        self.skip(k as usize).map(|_| v)
    }

    fn huff(&mut self, t: &Tree) -> io::Result<usize> {
        let w = peek(self.b, self.p);
        let mut i = 0;
        for k in 0..32 {
            let c = t.0[i][(w >> (31 - k) & 1) as usize];
            if c & LEAF != 0 {
                return self.skip(k + 1).map(|_| (c & !LEAF) as usize);
            }
            i = c as usize;
        }
        Err(bad("AAC Huffman code past 32 bits"))
    }
}

/// An ICS's window layout: short windows, bands coded, groups and their lengths in windows.
#[derive(Clone, Copy)]
struct Info {
    short: bool,
    max_sfb: usize,
    ng: usize,
    glen: [u8; 8],
}

fn ics_info(r: &mut Rd, bands: (&[u16], &[u16])) -> io::Result<Info> {
    if r.u(1)? == 1 {
        return Err(bad("AAC ics_reserved_bit set"));
    }
    let short = r.u(2)? == 2; // EIGHT_SHORT_SEQUENCE
    r.u(1)?; // window_shape
    let mut i = Info {
        short,
        max_sfb: 0,
        ng: 1,
        glen: [1, 0, 0, 0, 0, 0, 0, 0],
    };
    if short {
        i.max_sfb = r.u(4)? as usize;
        let g = r.u(7)?;
        for k in 0..7 {
            if g >> (6 - k) & 1 == 1 {
                i.glen[i.ng - 1] += 1;
            } else {
                (i.glen[i.ng], i.ng) = (1, i.ng + 1);
            }
        }
    } else {
        i.max_sfb = r.u(6)? as usize;
        if r.u(1)? == 1 {
            return Err(bad("AAC prediction (not AAC-LC)"));
        }
    }
    // the stock decoder indexes its band table up to max_sfb unchecked
    if i.max_sfb >= if short { bands.1 } else { bands.0 }.len() {
        return Err(bad("AAC max_sfb past the scalefactor bands"));
    }
    seen!(sfb_long max if short { 0 } else { i.max_sfb });
    seen!(sfb_short max if short { i.max_sfb } else { 0 });
    Ok(i)
}

/// Reads one individual_channel_stream: the window layout unless `common`, sections, scalefactors (intensity and noise
/// positions as coded, each kept in the stock decoder's range), pulse and TNS data; skips the spectral data code by
/// code.
fn ics(r: &mut Rd, common: Option<Info>, bands: (&[u16], &[u16])) -> io::Result<()> {
    let gg = r.u(8)? as i32; // global_gain
    let i = match common {
        Some(i) => i,
        None => ics_info(r, bands)?,
    };
    let (sb, esc) = if i.short { (3, 7) } else { (5, 31) };
    let mut cb = [[0u8; 64]; 8];
    for row in &mut cb[..i.ng] {
        let mut k = 0;
        while k < i.max_sfb {
            let c = r.u(4)? as u8;
            if c == 12 {
                return Err(bad("AAC reserved codebook"));
            }
            let mut n = 0;
            loop {
                let x = r.u(sb)? as usize;
                n += x;
                if k + n > i.max_sfb {
                    return Err(bad("AAC section past max_sfb"));
                }
                if x != esc {
                    break;
                }
            }
            // none in any encoder: enough of them overrun the stock decoder's 64 sections (a panic)
            if n == 0 {
                return Err(bad("AAC empty section"));
            }
            row[k..k + n].fill(c);
            k += n;
        }
    }
    // scalefactors, offset as the stock decoder keeps them (normal: from global_gain; noise: global_gain − 90, + 100;
    // intensity: 0, + 155): one out of 0..256 fails its decode of this element, after the elements before it in the
    // access unit decoded (their overlap a frame ahead of the others')
    let (t, mut pcm) = (trees(), true);
    let (mut normal, mut noise, mut is) = (gg, gg + 10, 155);
    for row in &cb[..i.ng] {
        for &c in &row[..i.max_sfb] {
            let (s, d) = match c {
                0 => continue,
                13 if pcm => {
                    seen!(noise);
                    pcm = false;
                    (&mut noise, r.u(9)? as i32 - 256)
                }
                13 => (&mut noise, r.huff(&t[0])? as i32 - 60),
                14 | 15 => {
                    seen!(intensity);
                    (&mut is, r.huff(&t[0])? as i32 - 60)
                }
                _ => (&mut normal, r.huff(&t[0])? as i32 - 60),
            };
            *s += d;
            if !(0..256).contains(&*s) {
                return Err(bad("AAC scalefactor out of range"));
            }
        }
    }
    if r.u(1)? == 1 {
        // pulse_data: number_pulse, pulse_start_sfb, then offset and amplitude per pulse
        seen!(pulse);
        if i.short {
            return Err(bad("AAC pulse data in short windows"));
        }
        let n = r.u(2)? as usize + 1;
        r.u(6)?;
        r.skip(9 * n)?;
    }
    if r.u(1)? == 1 {
        // tns_data (orders as AAC-LC allows; a short window's 3 bits can't pass its 7)
        seen!(tns);
        let (w, nf, len, ord, max) = if i.short {
            seen!(tns_short);
            (8, 1, 4, 3, 7)
        } else {
            (1, 2, 6, 5, 12)
        };
        for _ in 0..w {
            let f = r.u(nf)?;
            let res = if f > 0 { r.u(1)? } else { 0 };
            for _ in 0..f {
                r.u(len)?;
                let o = r.u(ord)?;
                if o > max {
                    return Err(bad("AAC TNS order"));
                }
                if o > 0 {
                    r.u(1)?; // direction
                    let compress = r.u(1)?;
                    r.skip(o as usize * (3 + res - compress) as usize)?;
                }
            }
        }
    }
    if r.u(1)? == 1 {
        return Err(bad("AAC gain control (not AAC-LC)"));
    }
    let off = if i.short { bands.1 } else { bands.0 };
    for (row, &gl) in cb[..i.ng].iter().zip(&i.glen) {
        for (s, &c) in row[..i.max_sfb].iter().enumerate() {
            if (1..=11).contains(&c) {
                spectral(
                    r,
                    c,
                    (off[s + 1] - off[s]) as usize * gl as usize,
                    &t[c as usize],
                )?;
            }
        }
    }
    Ok(())
}

/// Skips `n` coefficients coded with spectral book `c`: codewords, the signs of unsigned books, book 11's escapes.
fn spectral(r: &mut Rd, c: u8, n: usize, t: &Tree) -> io::Result<()> {
    let (dim, base, signed) = match c {
        1 | 2 => (4, 3, true),
        3 | 4 => (4, 3, false),
        5 | 6 => (2, 9, true),
        7 | 8 => (2, 8, false),
        9 | 10 => (2, 13, false),
        _ => (2, 17, false),
    };
    for _ in 0..n / dim {
        let mut v = r.huff(t)?;
        if signed {
            continue;
        }
        let (mut signs, mut escs) = (0, 0);
        for _ in 0..dim {
            (signs, escs) = (
                signs + (v % base != 0) as usize,
                escs + (v % base == 16) as usize,
            );
            v /= base;
        }
        r.skip(signs)?;
        for _ in 0..escs {
            // N ones, a zero, N + 4 bits: N ≤ 8 (values up to 8191, as the decoders take)
            seen!(esc);
            let mut k = 0;
            while r.u(1)? == 1 {
                k += 1;
                if k > 8 {
                    return Err(bad("AAC escape past 8191"));
                }
            }
            r.skip(k + 4)?;
        }
    }
    Ok(())
}

/// The bit spans of one raw_data_block's channel elements; each must be a CPE where `layout` has one, else an SCE or
/// an LFE (the one-channel decoder there takes either: the span keeps its id).
fn spans(
    au: &[u8],
    layout: &[(u8, [u8; 2])],
    bands: (&[u16], &[u16]),
    out: &mut Vec<(usize, usize)>,
) -> io::Result<()> {
    out.clear();
    let mut r = Rd {
        b: au,
        p: 0,
        n: au.len() * 8,
    };
    // up to END, or as the stock decoder until fewer than 4 bits are left
    while r.n - r.p > 3 {
        let s = r.p;
        let id = r.u(3)? as u8;
        match id {
            SCE | CPE | LFE => {
                if layout
                    .get(out.len())
                    .is_none_or(|e| (e.0 == CPE) != (id == CPE))
                {
                    return Err(bad("AAC elements not those of the channel configuration"));
                }
                r.u(4)?; // element_instance_tag
                if id == CPE {
                    let mut common = None;
                    if r.u(1)? == 1 {
                        let i = ics_info(&mut r, bands)?;
                        match r.u(2)? {
                            1 => {
                                seen!(ms);
                                seen!(ms_short += i.short as usize);
                                r.skip(i.ng * i.max_sfb)? // ms_used
                            }
                            2 => {
                                seen!(ms_all);
                            }
                            3 => return Err(bad("AAC ms_mask_present 3")),
                            _ => {}
                        }
                        common = Some(i);
                    } else {
                        seen!(own_windows);
                    }
                    ics(&mut r, common, bands)?;
                    ics(&mut r, common, bands)?;
                } else {
                    ics(&mut r, None, bands)?;
                }
                out.push((s, r.p));
            }
            2 => return Err(unsupported("AAC coupling channel element")),
            4 => {
                // DSE: tag, byte alignment flag, count (escaped), the bytes
                r.u(4)?;
                let align = r.u(1)?;
                let mut n = r.u(8)?;
                if n == 255 {
                    seen!(dse_esc);
                    n += r.u(8)?;
                }
                if align == 1 {
                    r.skip(r.p.wrapping_neg() & 7)?;
                }
                r.skip(8 * n as usize)?;
            }
            5 => return Err(unsupported("AAC program config element")),
            6 => {
                // FIL: count (escaped), the bytes
                let mut n = r.u(4)?;
                if n == 15 {
                    seen!(fil_esc);
                    n = n + r.u(8)? - 1;
                }
                r.skip(8 * n as usize)?;
            }
            _ => break, // END
        }
    }
    Ok(())
}

fn unsupported(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, m)
}

/// Bits `a..z` of `au` as an access unit of their own: the element, END, zeros to the byte boundary.
fn wrap(au: &[u8], a: usize, z: usize, out: &mut Vec<u8>) {
    out.clear();
    let mut p = a;
    while z - p >= 8 {
        out.push((peek(au, p) >> 24) as u8);
        p += 8;
    }
    // the last k < 8 bits, END: one byte or two
    let k = (z - p) as u32;
    let w = ((peek(au, p).checked_shr(32 - k).unwrap_or(0) << 3 | 7) << (13 - k)) as u16;
    out.push((w >> 8) as u8);
    if k > 5 {
        out.push(w as u8);
    }
}

/// A channel element's decoder and the planes its channels go to.
struct El {
    dec: AacDecoder,
    id: u8,
    planes: [u8; 2],
}

/// Decodes AAC-LC of channel configurations 3–7, one stock decoder per element position.
pub(crate) struct Split {
    els: Vec<El>,
    bands: (&'static [u16], &'static [u16]),
    layout: &'static [(u8, [u8; 2])],
    spans: Vec<(usize, usize)>,
    au: Vec<u8>,
    out: Vec<f32>,
    pub ch: u16,
}

impl Split {
    /// From an AudioSpecificConfig: AAC-LC, a standard rate, 1024-sample frames, configuration 3–7.
    pub(crate) fn new(asc: &[u8]) -> io::Result<Split> {
        let mut r = Rd {
            b: asc,
            p: 0,
            n: asc.len() * 8,
        };
        let (ot, sfi, cc, short) = (r.u(5)?, r.u(4)? as u8, r.u(4)? as u16, r.u(1)?);
        if ot != 2 || sfi > 12 || short == 1 {
            return Err(io::Error::other(
                "AAC of more than two channels: AAC-LC at a standard rate only",
            ));
        }
        let (Some(ch), Some(&layout)) = (channels(cc), LAYOUTS.get((cc as usize).wrapping_sub(3)))
        else {
            return Err(io::Error::other(format!("AAC channel configuration {cc}")));
        };
        let els = (layout.iter())
            .map(|&(id, planes)| {
                // the element's AudioSpecificConfig: AAC-LC, this rate, one channel or two
                let n = if id == CPE { 2 } else { 1 };
                let mut p = CodecParameters::new();
                p.for_codec(CODEC_TYPE_AAC)
                    .with_extra_data(vec![0x10 | sfi >> 1, (sfi & 1) << 7 | n << 3].into());
                let dec = AacDecoder::try_new(&p, &DecoderOptions::default());
                Ok(El {
                    dec: dec.map_err(io::Error::other)?,
                    id,
                    planes,
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Split {
            els,
            bands: bands(sfi),
            layout,
            spans: vec![],
            au: vec![],
            out: vec![0.0; 1024 * ch as usize],
            ch,
        })
    }

    /// One access unit to interleaved f32, 1024 frames. An element missing from it leaves its planes silent; an
    /// error concerns this packet only.
    pub(crate) fn decode(&mut self, pkt: &[u8]) -> io::Result<&[f32]> {
        spans(pkt, self.layout, self.bands, &mut self.spans)?;
        let ch = self.ch as usize;
        self.out.fill(0.0);
        for (e, &(a, z)) in self.els.iter_mut().zip(&self.spans) {
            wrap(pkt, a, z, &mut self.au);
            let d = e.dec.decode(&Packet::new_from_slice(0, 0, 0, &self.au));
            let AudioBufferRef::F32(d) = d.map_err(io::Error::other)? else {
                return Err(io::Error::other("AAC decoder output not f32"));
            };
            if d.frames() * ch != self.out.len() {
                return Err(io::Error::other("AAC element of another frame length"));
            }
            for (k, &p) in e.planes[..1 + (e.id == CPE) as usize].iter().enumerate() {
                for (o, &x) in self.out.chunks_exact_mut(ch).zip(d.chan(k)) {
                    o[p as usize] = x;
                }
            }
        }
        Ok(&self.out)
    }

    /// Forgets every element's overlap state.
    pub(crate) fn reset(&mut self) {
        for e in &mut self.els {
            e.dec.reset();
        }
    }
}
