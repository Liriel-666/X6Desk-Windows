//! What a track's channels are, and how they are heard on two ([`Layout`]): mono, stereo, loudspeakers (AAC channel
//! configurations 3 and 5–7, mixed to stereo by ITU-R BS.775: [`bs775`]) or first-order ambisonics ([`Foa`]): the
//! X5's 360° audio (configuration 4, W first: [`X5`]) or a track whose `SA3D` box declares AmbiX ([`AMBIX`]). The one
//! place that knows the camera's convention: a calibration changes this file alone.

use crate::{
    aacsplit,
    mp4::{Codec, Sa3d, Track},
};
use std::{
    collections::HashSet,
    f32::consts::FRAC_1_SQRT_2,
    path::Path,
    sync::{Mutex, PoisonError},
};
use symphonia::core::audio::Channels;

#[cfg(test)]
mod tests;

/// What a track's channels are; [`crate::audio::Aac::stereo`] hears them on two by it.
#[derive(Clone, Copy, Debug)]
pub enum Layout {
    /// The channel given on both sides: 0 of one, or W of an ambisonic track x5desk does not take ([`Layout::of`]).
    Mono(u8),
    /// As decoded: the X5's own two-channel recordings are dual mono (L = R).
    Stereo,
    /// Loudspeakers, the decoder's planes in mask order (ffmpeg's: 3.0, 5.0, 5.1, 7.1), mixed by [`bs775`].
    Speakers(Channels),
    /// First-order ambisonics: W on both sides (`w`·channel 0); the decode that follows the view is a path of its own.
    Foa(&'static Foa),
}

/// [`Layout::Foa`]s are equal when they are the same static, whatever its values: a calibration that gives [`X5`]
/// [`AMBIX`]'s values keeps the two apart.
impl PartialEq for Layout {
    fn eq(&self, o: &Layout) -> bool {
        match (self, o) {
            (Layout::Mono(a), Layout::Mono(b)) => a == b,
            (Layout::Stereo, Layout::Stereo) => true,
            (Layout::Speakers(a), Layout::Speakers(b)) => a == b,
            (Layout::Foa(a), Layout::Foa(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }
}

/// A first-order ambisonic source: W and the dipoles (body frame, or the file's) from the decoder's channels c0..c3.
/// Not comparable by value: [`Layout`] compares which static it is.
#[derive(Debug)]
pub struct Foa {
    /// Gain on the whole field, to the two-channel modes' level: W = w·c0, dipoles D = w·EQ(axes·c).
    pub w: f32,
    /// Rows x, y, z (forward, left, up) relative to c0 as stored: dipole i = Σ_k axes[i][k]·c_k (sign, order, gain).
    pub axes: [[f32; 4]; 3],
    /// What makes the dipoles SN3D-equivalent.
    pub eq: Eq,
    /// False until order, polarity, front and gains are settled: only W is used then.
    pub known: bool,
}

/// The dipoles' equalisation to SN3D. A flat gain; raw pressure gradients would need a first-order integrator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eq {
    Flat(f32),
}

/// ACN's W Y Z X: x = c3, y = c1, z = c2.
const ACN: [[f32; 4]; 3] = [
    [0.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// The X5's 360° audio (configuration 4: CPE.L, CPE.R, SCE 0, SCE 1). c0 is W, the omni channel (high confidence). The
/// dipoles are a weak lean, unconfirmed until the user's clap recording (U1b): ACN (W Y Z X), front = lens 1 (track 0,
/// the panorama's centre), which makes them stab's body axes as they stand (X along lens 1, Y left, Z up); their
/// gains are likely not SN3D as stored (c3 up to +10 dB over W in the mid band). `w`: 1.0 until a paired level
/// recording (U1a).
pub static X5: Foa = Foa {
    w: 1.0,
    axes: ACN,
    eq: Eq::Flat(1.0),
    known: false,
};

/// AmbiX (ACN W Y Z X, SN3D) as an `SA3D` box declares it, in the file's frame (x forward, y left, z up).
pub static AMBIX: Foa = Foa {
    w: 1.0,
    axes: ACN,
    eq: Eq::Flat(1.0),
    known: true,
};

impl Layout {
    /// From an AAC track's channel configuration and its `SA3D` box. Without a box: 1 mono, 2 stereo, 4 the X5's 360°
    /// audio, 3 and 5–7 loudspeakers; one the decoder refuses (0, a PCE; 8–15) channel 0. A box on one or two channels
    /// is ignored, without a log line: they play as decoded (one channel is W alone either way, and no ambisonic
    /// layout of the RFC has two). Otherwise a box makes the track ambisonic: first-order AmbiX in configuration 4
    /// (version 0, periphonic, order 1, ACN, SN3D, 4 channels, the identity map, as ffmpeg takes it) is [`AMBIX`]; any
    /// other box is W alone, with a log line (once per box and configuration: a decoder is made at every play or
    /// seek of the editor's preview): the channel the map gives the first component (W in ACN and FuMa alike),
    /// channel 0 if the configuration has no such channel or the box no map (a malformed box never gets here:
    /// `Sa3d::parse`).
    pub fn of(config: u16, sa3d: Option<&Sa3d>) -> Layout {
        let (l, odd) = Layout::pick(config, sa3d);
        if let Some(s) = odd {
            once(&s);
        }
        l
    }

    /// [`Layout::of`], its log line given back.
    fn pick(config: u16, sa3d: Option<&Sa3d>) -> (Layout, Option<String>) {
        if let Some(s) = sa3d.filter(|_| !matches!(config, 1 | 2)) {
            let ambix = (s.version, s.kind, s.order, s.ordering, s.norm) == (0, 0, 1, 0, 0);
            if ambix && s.map == [0, 1, 2, 3] && config == 4 {
                return (Layout::Foa(&AMBIX), None);
            }
            let c = match s.map.first() {
                Some(&w) if channels(config).is_some_and(|n| w < n as u32) => w as u8,
                _ => 0,
            };
            // the map is short: `Sa3d::parse` takes 66 channels at most
            let what = match s.version {
                0 => format!(
                    "SA3D type {:#x}, order {}, ordering {}, normalisation {}, map {:?}",
                    s.kind, s.order, s.ordering, s.norm, s.map
                ),
                v => format!("SA3D version {v}"),
            };
            let line = format!(
                "{what} in AAC channel configuration {config}: x5desk takes first-order AmbiX in configuration 4: \
                 channel {c} alone, as W"
            );
            return (Layout::Mono(c), Some(line));
        }
        let front = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE;
        let back = Channels::REAR_LEFT | Channels::REAR_RIGHT;
        let l = match config {
            2 => Layout::Stereo,
            3 => Layout::Speakers(front),
            4 => Layout::Foa(&X5),
            5 => Layout::Speakers(front | back),
            6 => Layout::Speakers(front | Channels::LFE1 | back),
            7 => Layout::Speakers(
                front | Channels::LFE1 | back | Channels::SIDE_LEFT | Channels::SIDE_RIGHT,
            ),
            _ => Layout::Mono(0),
        };
        (l, None)
    }
}

/// The channels of AAC channel configuration `config` ([`Codec::Aac`]'s `ch`), 8 of 7; None for one the decoder refuses
/// (0, whose PCE says them; 8–15).
pub fn channels(config: u16) -> Option<u16> {
    match config {
        1 | 2 => Some(config),
        _ => aacsplit::channels(config),
    }
}

/// What an AAC track's channels are, in a word: `mono`, `stereo`, `surround` (loudspeakers) or `ambisonic` (the X5's
/// 360° audio, or an `SA3D` box on more than two channels, also one heard as W alone). None for another codec or a
/// channel configuration the decoder refuses.
pub fn kind(t: &Track) -> Option<&'static str> {
    let Codec::Aac { ch: config, .. } = t.codec else {
        return None;
    };
    let ch = channels(config)?;
    Some(match Layout::pick(config, t.sa3d.as_ref()).0 {
        Layout::Mono(_) if ch == 1 => "mono",
        Layout::Stereo => "stereo",
        Layout::Speakers(_) => "surround",
        Layout::Mono(_) | Layout::Foa(_) => "ambisonic",
    })
}

/// The trailer's audio mode (#61, `insv::Meta::audio_mode`) of the 360° audio setting.
pub const MODE: u32 = 10;

/// Says once per file that recording `p`'s trailer (audio mode `mode`) and its first AAC track (among `ts`) disagree
/// about 360° audio: [`MODE`] over a track of other than four channels, or four over another mode. The track decides
/// how it is heard. Whether it said so.
pub fn check(p: &Path, mode: u32, ts: &[Track]) -> bool {
    let config = ts.iter().find_map(|t| match t.codec {
        Codec::Aac { ch, .. } => Some(ch),
        _ => None,
    });
    let Some(c) = config.filter(|&c| (c == 4) != (mode == MODE)) else {
        return false;
    };
    once(&format!(
        "{}: audio mode {mode} in the trailer, AAC channel configuration {c}: heard by its channels",
        p.display()
    ))
}

/// Prints `line` on stderr, the first time only; whether it did.
fn once(line: &str) -> bool {
    static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut s = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    let new = s.get_or_insert_default().insert(line.into());
    if new {
        eprintln!("{line}");
    }
    new
}

/// Stereo weights of each channel of `cs`, in mask order (as decoders interleave them), as in ITU-R BS.775: front
/// left and right as they are, centres and the other sides at −3 dB, no LFE (so peaks may pass 1.0); one channel on
/// both sides.
pub fn bs775(cs: Channels) -> [[f32; 2]; 32] {
    const H: f32 = FRAC_1_SQRT_2;
    let l = Channels::REAR_LEFT
        | Channels::FRONT_LEFT_CENTRE
        | Channels::SIDE_LEFT
        | Channels::TOP_FRONT_LEFT
        | Channels::TOP_REAR_LEFT
        | Channels::REAR_LEFT_CENTRE
        | Channels::FRONT_LEFT_WIDE
        | Channels::FRONT_LEFT_HIGH;
    let r = Channels::REAR_RIGHT
        | Channels::FRONT_RIGHT_CENTRE
        | Channels::SIDE_RIGHT
        | Channels::TOP_FRONT_RIGHT
        | Channels::TOP_REAR_RIGHT
        | Channels::REAR_RIGHT_CENTRE
        | Channels::FRONT_RIGHT_WIDE
        | Channels::FRONT_RIGHT_HIGH;
    let (mut w, c) = ([[0f32; 2]; 32], cs.count());
    for (w, p) in w.iter_mut().zip(cs.iter()) {
        *w = match p {
            _ if c == 1 => [1.0, 1.0],
            Channels::FRONT_LEFT => [1.0, 0.0],
            Channels::FRONT_RIGHT => [0.0, 1.0],
            Channels::LFE1 | Channels::LFE2 => [0.0, 0.0],
            _ if l.contains(p) => [H, 0.0],
            _ if r.contains(p) => [0.0, H],
            _ => [H, H],
        };
    }
    w
}

/// One frame of channels `f` on two by weights `w` ([`bs775`]). 0 + x·1 + y·0 = x: mono and stereo pass bit-exact.
pub fn mix(f: &[f32], w: &[[f32; 2]]) -> [f32; 2] {
    let mut o = [0f32; 2];
    for (x, w) in f.iter().zip(w) {
        o = [o[0] + x * w[0], o[1] + x * w[1]];
    }
    o
}
