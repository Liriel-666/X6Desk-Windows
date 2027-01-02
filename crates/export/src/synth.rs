//! A synthetic X5 recording for tests, CPU only (feature `synth`): both lenses as H.264 High tracks of
//! `video::check`'s I_PCM pictures in one file, an IDR every `GOP` frames with skipped P pictures between, at the
//! X5's 29.97 fps, the `moov` last, then a V3 trailer with a synthetic calibration as the X5 writes it (no IMU; no
//! audio, or `media::synth`'s: `insv_aac`). Every picture decodes exactly on a decoder that takes High; about 1 MB per
//! lens for 300 frames at 256². Its lenses show one grey each per GOP or, with `Look::Pattern`, patterns that tell
//! views and lenses apart.

use media::{
    foa, insv,
    mp4::{self, Codec},
    mux::Mux,
    synth::{Stream, track},
};
use std::{fs::OpenOptions, io, io::Write, path::Path};
use video::check;

/// An IDR every this many frames.
pub const GOP: u32 = 30;
/// Timescale, frame duration.
pub const FPS: [u32; 2] = [30000, 1001];

/// X5-like lens calibration (stitch's tests' own; lens type 113), as trailer field #111 holds it.
pub(crate) const CAL: &str = "2_2.000000_4270.000_4271.000_2690.000_2685.000_-0.500_0.100_90.000_0.000000_0.000000_0.000000_0.20000000_1.50000000_-0.80000000_-3.50000000_0.00000000_-0.00250000_-0.00150000_0.00500000_0.01000000_-0.00200000_-0.00250000_0.00020000_-0.02500000_10752_5376_113_2.000000_4272.000_4273.000_8070.000_2680.000_0.500_-0.100_90.500_0.000500_0.000050_-0.031500_0.24000000_1.45000000_-0.90000000_-3.20000000_0.00000000_-0.00100000_-0.00010000_0.01300000_-0.00300000_-0.00700000_0.00200000_-0.01200000_0.01700000_10752_5376_113_394240";

/// What the lenses' pictures show.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Look {
    /// One grey per lens and GOP. The stitch's colour fit evens the two lenses into one grey all round, so every
    /// view of it looks the same.
    #[default]
    Grey,
    /// That grey with another (100 levels away) in a pattern of period 16: on lens 0 in bands 8 rows high, on lens
    /// 1 in 8 × 8 squares. The colour fit (a gain and an offset per lens) keeps it, so views at other aims differ and
    /// each lens's pattern tells where it shows: bands at the panorama's centre, squares behind.
    Pattern,
}

/// `frames` frames of `side` × `side` per lens (a multiple of 16) at `p`. Each GOP is one grey per lens.
pub fn insv(p: &Path, frames: u32, side: u32) -> io::Result<()> {
    write(p, frames, side, None, Look::Grey, None)
}

/// `insv` with the lenses' pictures as `look` says.
pub fn insv_as(p: &Path, frames: u32, side: u32, look: Look) -> io::Result<()> {
    write(p, frames, side, None, look, None)
}

/// `insv` with sound `a` from the first frame on (all its packets, no edit list: as the X5 writes them), and its audio
/// mode in the trailer: 360° audio for four channels, else AI wind reduction, the X5's usual.
pub fn insv_aac(p: &Path, frames: u32, side: u32, a: &Stream) -> io::Result<()> {
    write(p, frames, side, None, Look::Grey, Some(a))
}

/// `insv` with frame `k` of both lenses broken: VideoToolbox conceals it and the P pictures after it up to the next
/// IDR (`Decoder::failed`); Vulkan Video fails the decode instead.
pub fn damaged(p: &Path, frames: u32, side: u32, k: u32) -> io::Result<()> {
    write(p, frames, side, Some(k), Look::Grey, None)
}

/// The luma of GOP `g` on lens `l`, within video range.
fn luma(g: u32, l: u32) -> u8 {
    (16 + (g * 40 + l * 100) % 220) as u8
}

/// The IDR of GOP `g` on lens `l`.
fn idr(side: u32, g: u32, l: u32, look: Look) -> Vec<u8> {
    let y = luma(g, l);
    if look == Look::Grey {
        return check::flat(side, g % 2, y);
    }
    // within video range either way
    let o = if y < 128 { y + 100 } else { y - 100 };
    match l {
        0 => check::picture(side, g % 2, |_, r| if r & 8 == 0 { o } else { y }),
        _ => check::picture(side, g % 2, |c, r| if (c ^ r) & 8 == 0 { o } else { y }),
    }
}

fn write(
    p: &Path,
    frames: u32,
    side: u32,
    bad: Option<u32>,
    look: Look,
    snd: Option<&Stream>,
) -> io::Result<()> {
    let ps = check::sets(side, true);
    let mut m = Mux::create(p)?;
    let mut t = [0; 2];
    for t in &mut t {
        *t = m.track(
            Codec::Avc {
                ps: ps.clone(),
                nal: 4,
            },
            FPS[0],
            side,
            side,
            false,
        )?;
    }
    let mut aac = match snd {
        Some(s) => Some((track(&mut m, s)?, s.1.iter().enumerate().peekable())),
        None => None,
    };
    let mut b = vec![];
    for k in 0..frames {
        let (g, i) = (k / GOP, k % GOP);
        for (l, &t) in t.iter().enumerate() {
            // frame_num has 4 bits: it wraps within a GOP
            let nal = match () {
                _ if bad == Some(k) => check::broken(g % 2),
                _ if i == 0 => idr(side, g, l as u32, look),
                _ => check::skip(side, i % 16),
            };
            b.clear();
            b.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            b.extend_from_slice(&nal);
            let ts = k as i64 * FPS[1] as i64;
            m.write(t, &b, ts, ts, FPS[1], i == 0)?;
        }
        // the sound up to the frame's end; all of it after the last
        if let Some((t, x)) = &mut aac {
            let end = match k + 1 == frames {
                true => i64::MAX,
                false => (k as i64 + 1) * FPS[1] as i64 * 48000 / FPS[0] as i64,
            };
            while let Some((j, a)) = x.next_if(|(j, _)| (*j as i64) * 1024 < end) {
                let ts = j as i64 * 1024;
                m.write(*t, a, ts, ts, 1024, true)?;
            }
        }
    }
    m.finish(false)?;
    let mode = snd.map(|s| match mp4::asc_info(&s.0) {
        Ok((_, 4)) => foa::MODE,
        _ => 9,
    });
    let mut f = OpenOptions::new().append(true).open(p)?;
    f.write_all(&trailer(frames, mode))
}

/// The trailer: metadata (camera, calibration, dual track, dual fisheye, H.264, rate, frames, the audio mode if any),
/// its record header, the V3 footer.
fn trailer(frames: u32, mode: Option<u32>) -> Vec<u8> {
    fn varint(b: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            b.push(v as u8 | 0x80);
            v >>= 7;
        }
        b.push(v as u8);
    }
    let int = |b: &mut Vec<u8>, tag: u64, v: u64| {
        varint(b, tag << 3);
        varint(b, v);
    };
    let bytes = |b: &mut Vec<u8>, tag: u64, v: &[u8]| {
        varint(b, tag << 3 | 2);
        varint(b, v.len() as u64);
        b.extend_from_slice(v);
    };
    // the camera first: read as a box header, its bytes give a length past the file's end (`Mp4::open` stops there)
    let mut md = vec![];
    bytes(&mut md, 2, b"Insta360 X5");
    bytes(&mut md, 111, CAL.as_bytes());
    let mut r = vec![];
    int(&mut r, 1, FPS[0] as u64);
    int(&mut r, 2, FPS[1] as u64);
    bytes(&mut md, 78, &r);
    int(&mut md, 40, frames as u64);
    if let Some(x) = mode {
        int(&mut md, 61, x as u64);
    }
    int(&mut md, 129, 2);
    int(&mut md, 131, 3);
    int(&mut md, 132, 1);
    let n = md.len() as u32;
    md.extend_from_slice(&[0, insv::METADATA]);
    md.extend_from_slice(&n.to_le_bytes());
    let mut foot = [0u8; 72];
    foot[32..36].copy_from_slice(&(n + 6 + 72).to_le_bytes());
    foot[36..40].copy_from_slice(&3u32.to_le_bytes());
    foot[40..].copy_from_slice(b"8db42d694ccc418790edff439fe026bf");
    md.extend_from_slice(&foot);
    md
}
