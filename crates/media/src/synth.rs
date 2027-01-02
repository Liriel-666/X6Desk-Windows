//! AAC tracks for tests (feature `synth`), CPU only: tones from the workspace's encoder on one or two channels, or on
//! four as the X5's 360° audio.

use crate::{
    aacenc::Enc,
    mp4::{Codec, asc_info},
    mux::Mux,
};
use std::{f32::consts::TAU, io, path::Path};

/// An AAC-LC track at 48 kHz: its ASC and access units, 1024 frames each.
pub type Stream = (Vec<u8>, Vec<Vec<u8>>);

/// `secs` s of `hz[c]` on channel c: the even channels rise from 0.05 to 0.45, the odd ones fall from 0.45 to 0.05.
/// Four are channel configuration 4 (W first, the other three in the dipoles' places). None: a layout the decoder
/// refuses by the ASC alone, configuration 0 (a program config element would say which), over packets that are no
/// audio.
pub fn aac(hz: &[f32], secs: u32) -> Stream {
    match hz {
        [] => (vec![0x11, 0x80], vec![vec![0x5a; 16]; 47 * secs as usize]),
        [_] | [_, _] => tones(hz, 0, secs),
        // as the standard has them: the centre, the front pair, the rear
        &[w, y, z, x] => {
            let (c, p, r) = (
                tones(&[z], 2, secs).1,
                tones(&[w, y], 0, secs).1,
                tones(&[x], 3, secs).1,
            );
            let aus = (c.iter().zip(&p).zip(&r))
                .map(|((c, p), r)| {
                    let mut r = bits(r);
                    r[6] = 1; // element_instance_tag 1: the second single channel
                    let b = [bits(c), bits(p), r, vec![1; 3]].concat();
                    let byte = |b: &[u8]| (0..8).fold(0, |a, i| a << 1 | b.get(i).unwrap_or(&0));
                    b.chunks(8).map(byte).collect()
                })
                .collect();
            (vec![0x11, 0xa0], aus)
        }
        _ => panic!("tones on {} channels", hz.len()),
    }
}

/// `hz` on one or two channels, the first being channel `c0` of `aac`'s.
fn tones(hz: &[f32], c0: usize, secs: u32) -> Stream {
    let (ch, n) = (hz.len(), 48000 * secs as usize);
    let pcm: Vec<f32> = (0..n * ch)
        .map(|i| {
            let (k, c) = (i / ch, i % ch);
            let r = k as f32 / n as f32;
            let g = 0.05
                + 0.4
                    * if (c0 + c).is_multiple_of(2) {
                        r
                    } else {
                        1.0 - r
                    };
            (TAU * hz[c] * k as f32 / 48000.0).sin() * g
        })
        .collect();
    let mut e = Enc::new(48000, ch as u16, 64000 * ch as u32).unwrap();
    let mut aus = vec![];
    e.push(&pcm, |a, _, _| aus.push(a.to_vec()));
    e.finish(|a, _, _| aus.push(a.to_vec()));
    (e.asc().to_vec(), aus)
}

/// The bits of an access unit's element, without the END (three ones) and the zeros to the byte that the encoder closes
/// it with.
fn bits(au: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = (au.iter())
        .flat_map(|b| (0..8).map(move |i| b >> (7 - i) & 1))
        .collect();
    let end = v.iter().rposition(|&b| b == 1).unwrap();
    v.truncate(end - 2);
    v
}

/// A track for `s` in `m`, its timescale 48 kHz.
pub fn track(m: &mut Mux, s: &Stream) -> io::Result<usize> {
    let (rate, ch) = asc_info(&s.0)?;
    let asc = s.0.clone();
    m.track(Codec::Aac { asc, rate, ch }, rate, 0, 0, false)
}

/// 2 s of `aac` alone as an M4A at `p` (pts from 0, no edit list); its ASC.
pub fn m4a(p: &Path, hz: &[f32]) -> Vec<u8> {
    let s = aac(hz, 2);
    let mut m = Mux::create(p).unwrap();
    let t = track(&mut m, &s).unwrap();
    for (k, a) in s.1.iter().enumerate() {
        let k = k as i64 * 1024;
        m.write(t, a, k, k, 1024, true).unwrap();
    }
    m.finish(false).unwrap();
    s.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Aac;

    fn planes(s: &Stream) -> Vec<f32> {
        let (mut a, mut v) = (Aac::new(&s.0).unwrap(), vec![]);
        for au in &s.1 {
            v.extend_from_slice(a.decode(au).unwrap());
        }
        v
    }

    /// Four channels decode to the samples of the streams they were joined from, bit for bit: W and Y the pair's, then
    /// Z and X.
    #[test]
    fn joined() {
        let hz = [500.0, 700.0, 900.0, 1100.0];
        let (q, p) = (planes(&aac(&hz, 1)), planes(&aac(&hz[..2], 1)));
        let (z, x) = (
            planes(&tones(&hz[2..3], 2, 1)),
            planes(&tones(&hz[3..], 3, 1)),
        );
        assert!(q.len() == 2 * p.len() && z.len() == x.len());
        assert!(z.iter().any(|v| v.abs() > 0.3) && x.iter().any(|v| v.abs() > 0.3));
        for (k, f) in q.as_chunks::<4>().0.iter().enumerate() {
            let want = [p[2 * k], p[2 * k + 1], z[k], x[k]];
            assert_eq!(*f, want, "frame {k}");
        }
    }
}
