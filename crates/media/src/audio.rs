//! AAC-LC decode (symphonia) from demuxed packets, and playback through cpal on two channels ([`Aac::stereo`]). The
//! audio clock is the master clock: a decode thread fills a lock-free single-producer / single-consumer ring, the
//! device callback drains it and counts the frames it consumed. Without sound (no AAC track, no device)
//! [`Player::silent`] runs the same clock on wall time. The stream may run at another rate and channel count than the
//! source ([`Conv`]): the clock still counts source frames. A stream that stops for good (its device unplugged, or its
//! rate changed under it: CoreAudio pauses such a stream) hands the clock to a stand-in that runs on wall time, as the
//! silent player's, from where it stood.

use crate::{
    aacsplit::Split,
    foa::{self, Layout},
    mp4::{Codec, Mp4, Sa3d, Track, asc_info},
    resample::Resampler,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*},
    },
    thread,
    time::{Duration, Instant},
};
use symphonia::{
    core::{
        audio::SampleBuffer,
        codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder, DecoderOptions},
        formats::Packet,
    },
    default::codecs::AacDecoder,
};

fn err(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::other(e)
}

pub struct Aac {
    dec: Dec,
    pub rate: u32,
    /// Channels: 1–6, or 8 for configuration 7.
    pub ch: u16,
    /// What the channels are: [`Aac::stereo`] hears them on two by it. [`Layout::of`] fits `ch`; one set by hand need
    /// not (`stereo` still gives two samples a frame).
    pub layout: Layout,
    /// [`Aac::stereo`]'s frame.
    st: Vec<f32>,
}

enum Dec {
    /// Channel configurations 1 and 2: symphonia's decoder on the whole access unit.
    One(Box<AacDecoder>, Option<SampleBuffer<f32>>),
    /// 3–7: each channel element on a stock decoder of its own.
    Split(Split),
}

impl Aac {
    /// An ASC alone (the live outputs get no track), the layout by its channel configuration. AAC-LC of channel
    /// configuration 1 to 7. Configurations 1 and 2 run on symphonia's decoder alone; 3–7 split each access unit into
    /// its channel elements for decoders of one or two channels (`aacsplit`), the planes in ffmpeg's order
    /// (configuration 4, the X5's 360° audio: CPE.L = W, CPE.R, SCE 0, SCE 1). A program config element (configuration
    /// 0) or a coupling channel element is refused.
    pub fn new(asc: &[u8]) -> io::Result<Aac> {
        Aac::with(asc, None)
    }

    /// An AAC track: its ASC, as [`Aac::new`], and its `SA3D` box ([`Layout::of`]).
    pub fn of(t: &Track) -> io::Result<Aac> {
        let Codec::Aac { asc, .. } = &t.codec else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an AAC track",
            ));
        };
        Aac::with(asc, t.sa3d.as_ref())
    }

    /// The decoder of `asc`, the layout by its configuration and `sa3d`.
    fn with(asc: &[u8], sa3d: Option<&Sa3d>) -> io::Result<Aac> {
        let (rate, cc) = asc_info(asc)?;
        let (dec, ch) = if cc >= 3 {
            let s = Split::new(asc)?;
            let ch = s.ch;
            (Dec::Split(s), ch)
        } else {
            let mut p = CodecParameters::new();
            p.for_codec(CODEC_TYPE_AAC).with_extra_data(asc.into());
            let dec = AacDecoder::try_new(&p, &DecoderOptions::default()).map_err(err)?;
            (Dec::One(Box::new(dec), None), cc)
        };
        Ok(Aac {
            dec,
            rate,
            ch,
            layout: Layout::of(cc, sa3d),
            st: vec![],
        })
    }

    /// Decodes one raw AAC frame to interleaved f32 (1024 frames for AAC-LC), every plane as decoded. An error concerns
    /// this packet only.
    pub fn decode(&mut self, pkt: &[u8]) -> io::Result<&[f32]> {
        self.dec.decode(pkt)
    }

    /// [`Aac::decode`] on two channels, by the layout: one channel on both sides, stereo as decoded, loudspeakers by
    /// ITU-R BS.775 ([`foa::bs775`]), first-order ambisonics as W on both sides (`w`·channel 0), for good: the decode
    /// that follows the view is a path of its own. Into a buffer of its own, `decode`'s planes left as they are. Two
    /// samples a frame whatever `layout` says: one set by hand that does not fit the channels (stereo of other than
    /// two, loudspeakers of another count) gives the first two (one on both sides).
    pub fn stereo(&mut self, pkt: &[u8]) -> io::Result<&[f32]> {
        let ch = self.ch as usize;
        let x = self.dec.decode(pkt)?;
        let o = &mut self.st;
        o.clear();
        match self.layout {
            Layout::Stereo if ch == 2 => return Ok(x),
            Layout::Mono(c) => {
                // `Layout::of` gives one of the configuration's channels; a layout set by hand stays in the frame
                let c = (c as usize).min(ch - 1);
                o.extend(x.chunks_exact(ch).flat_map(|f| [f[c]; 2]))
            }
            Layout::Speakers(cs) if cs.count() == ch => {
                let w = foa::bs775(cs);
                o.extend(x.chunks_exact(ch).flat_map(|f| foa::mix(f, &w)));
            }
            // set by hand: `Layout::of` fits the channels
            Layout::Stereo | Layout::Speakers(_) => {
                o.extend(x.chunks_exact(ch).flat_map(|f| [f[0], f[1.min(ch - 1)]]))
            }
            Layout::Foa(a) => o.extend(x.chunks_exact(ch).flat_map(|f| [a.w * f[0]; 2])),
        }
        Ok(o)
    }

    /// Forgets the overlap state, before decoding from a new position.
    pub fn reset(&mut self) {
        match &mut self.dec {
            Dec::One(dec, _) => dec.reset(),
            Dec::Split(s) => s.reset(),
        }
    }
}

impl Dec {
    fn decode(&mut self, pkt: &[u8]) -> io::Result<&[f32]> {
        let (dec, out) = match self {
            Dec::One(dec, out) => (dec, out),
            Dec::Split(s) => return s.decode(pkt),
        };
        // symphonia 0.5 takes packets by boxed slice: one small allocation per frame
        let d = dec
            .decode(&Packet::new_from_slice(0, 0, 0, pkt))
            .map_err(err)?;
        let o = out.get_or_insert_with(|| SampleBuffer::new(d.capacity() as u64, *d.spec()));
        o.copy_interleaved_ref(d);
        Ok(o.samples())
    }
}

/// Interleaved audio of a source's rate and channels to the format a stream runs at ([`Conv::on`]): resampled
/// (stream frame n is at source time n / `rate` s exactly), then mono on both sides or the two sides mixed to mono.
pub struct Conv {
    rs: Resampler,
    from: u32,
    /// The stream's rate and channels.
    pub rate: u32,
    pub ch: u16,
    tmp: Vec<f32>,
}

impl Conv {
    /// `ch` to `och` channels: the same, or one to two and back.
    pub fn new(rate: u32, ch: u16, out: u32, och: u16) -> io::Result<Conv> {
        // X6 360° Audio is first-order AmbiX (W, Y, Z, X), not a
        // conventional 4-channel speaker layout. Decode it to a front-facing
        // stereo pair instead of asking the output device to play four channels.
        if ch != och && (ch.min(och), ch.max(och)) != (1, 2) && (ch, och) != (4, 2) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{ch} channels to {och}"),
            ));
        }
        Ok(Conv {
            rs: Resampler::new(rate, out, ch as usize)?,
            from: rate,
            rate: out,
            ch: och,
            tmp: vec![],
        })
    }

    /// The format a stream on `dev` runs at for audio of `rate` Hz and `ch` channels. macOS: the device's own rate
    /// and up to two of its channels (cpal's CoreAudio backend sets the device's hardware rate to the one asked for,
    /// for every app, and leaves it there; it fails on a rate the device lacks), else the source's. Elsewhere the
    /// source's: ALSA's plugins and PipeWire convert.
    pub fn on(dev: &cpal::Device, rate: u32, ch: u16) -> io::Result<Conv> {
        #[cfg(target_os = "macos")]
        if let Some(c) = (dev.default_output_config().ok())
            .and_then(|c| Conv::new(rate, ch, c.sample_rate(), c.channels().clamp(1, 2)).ok())
        {
            return Ok(c);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = dev;
        let och = if ch == 4 { 2 } else { ch };
        Conv::new(rate, ch, rate, och)
    }

    /// The most samples [`Conv::run`] appends for `n` source frames.
    pub fn most(&self, n: usize) -> usize {
        (n as u64 * self.rate as u64).div_ceil(self.from as u64) as usize * self.ch as usize
    }

    /// Appends the stream's samples for source samples `x`.
    pub fn run(&mut self, x: &[f32], out: &mut Vec<f32>) {
        if self.rs.ch == self.ch as usize {
            return self.rs.run(x, out);
        }
        self.tmp.clear();
        self.rs.run(x, &mut self.tmp);
        self.map(out)
    }

    /// Ends the stream: appends the resampler's last frames.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.rs.ch == self.ch as usize {
            return self.rs.finish(out);
        }
        self.tmp.clear();
        self.rs.finish(&mut self.tmp);
        self.map(out)
    }

    /// Forgets the stream (seek): the next sample is time 0 again.
    pub fn reset(&mut self) {
        self.rs.reset()
    }

    fn map(&self, out: &mut Vec<f32>) {
        match (self.rs.ch, self.ch) {
            // First-order AmbiX in ACN/SN3D order W, Y, Z, X. Two
            // virtual cardioids at ±45° facing the camera's forward (+X).
            // A generic channel-layout downmix is incorrect here: it can
            // cancel anti-phase components and produce a strongly unbalanced image.
            (4, 2) => out.extend(self.tmp.chunks_exact(4).flat_map(|s| {
                let [w, y, _z, x] = [s[0], s[1], s[2], s[3]];
                let side = 0.353_553_4 * y;
                let front = 0.5 * (w + x);
                [front + side, front - side]
            })),
            (2, 1) => out.extend(self.tmp.chunks_exact(2).map(|f| 0.5 * (f[0] + f[1]))),
            (1, 2) => out.extend(self.tmp.iter().flat_map(|&v| [v, v])),
            _ => out.extend(self.tmp.iter().copied()),
        }
    }
}

const RING: usize = 1 << 16; // f32 samples: 0.68 s of 48 kHz stereo

/// The channels `feed` hands over, whatever the track has ([`Aac::stereo`]); `Player::open_on` picks the stream for
/// them.
const CH: u16 = 2;

struct Shared {
    ring: Box<[AtomicU32]>,
    /// Samples written / read since start; only the producer moves `w`, only the callback `r`.
    w: AtomicUsize,
    r: AtomicUsize,
    /// The source's rate (the clock's and seeks' frames); the stream's rate and channels (the ring's frames).
    rate: u32,
    out: u32,
    ch: usize,
    /// Source frame being heard at the last device buffer.
    clock: AtomicU64,
    /// From there the clock runs on wall time (`z`: f64 bits of `clock` less the seconds from `t0` to that buffer
    /// times `rate`) up to `lim`, the end of the audio handed over that plays on without a gap: read between buffers
    /// (one per 10.7 ms on PipeWire) a stepping clock left 60 fps video a refresh with no frame due, then one with
    /// two. `lim` never drops within a seek epoch (except once, when a dead stream's stand-in takes again a seek the
    /// dying callback acknowledged: `tick`) and the callback stores it after `z`, so a reader that loads `lim` first
    /// never runs an old `z` past a new `lim`.
    z: AtomicU64,
    lim: AtomicU64,
    t0: Instant,
    /// Seek request (UI): epoch and target frame.
    req: AtomicU32,
    target: AtomicU64,
    /// Producer: the epoch it stopped for, its `w` at that moment (all older data is below it), its restart frame.
    seen: AtomicU32,
    fence: AtomicUsize,
    base: AtomicU64,
    /// Callback: the epoch whose old data it dropped. The producer writes nothing between `seen` and `ack`.
    ack: AtomicU32,
    eof: AtomicBool,
    paused: AtomicBool,
    quit: AtomicBool,
    vol: AtomicU32,
    /// The stream stopped for good; `stand` runs the callback's part on wall time instead.
    dead: AtomicBool,
    stand: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Shared {
    /// Source frames at `rate`, a stream at `out` Hz with `ch` channels.
    fn new(rate: u32, out: u32, ch: u16) -> Arc<Shared> {
        // 0.68 s at the stream's format, at least
        let k = (out as usize * ch as usize).div_ceil(96000);
        let n = RING * k.next_power_of_two();
        Arc::new(Shared {
            ring: (0..n).map(|_| AtomicU32::new(0)).collect(),
            w: AtomicUsize::new(0),
            r: AtomicUsize::new(0),
            rate,
            out,
            ch: ch as usize,
            clock: AtomicU64::new(0),
            z: AtomicU64::new(0),
            lim: AtomicU64::new(0),
            t0: Instant::now(),
            req: AtomicU32::new(0),
            target: AtomicU64::new(0),
            seen: AtomicU32::new(0),
            fence: AtomicUsize::new(0),
            base: AtomicU64::new(0),
            ack: AtomicU32::new(0),
            eof: AtomicBool::new(false),
            paused: AtomicBool::new(true),
            quit: AtomicBool::new(false),
            vol: AtomicU32::new(1f32.to_bits()),
            dead: AtomicBool::new(false),
            stand: Mutex::new(None),
        })
    }

    /// The stream reported `e`. One that stopped for good leaves the clock to a stand-in on wall time, from a seek
    /// to where it stood (unless one is pending): the decode thread restarts there, and the stand-in's first buffer
    /// (it waits for that restart, unless a callback still running acknowledged the seek: `tick`) takes the seek as a
    /// fresh callback would, so the clock goes on and later seeks still complete.
    fn lost(self: &Arc<Shared>, e: &cpal::Error) {
        use cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};
        if !matches!(e.kind(), DeviceNotAvailable | StreamInvalidated)
            || self.dead.swap(true, AcqRel)
        {
            return;
        }
        if self.ack.load(Acquire) == self.req.load(Relaxed) {
            self.target.store(self.clock.load(Relaxed), Relaxed);
            self.req.fetch_add(1, Release);
        }
        let s = self.clone();
        let th = thread::Builder::new()
            .name("audio stand-in".into())
            .spawn(move || tick(&s, false));
        *self.stand.lock().unwrap_or_else(|e| e.into_inner()) = th.ok();
    }
}

const HIST: usize = 32;

/// Device-callback state, in stream frames from the last seek target `base` (a source frame; the clock never reads
/// earlier): `d` = the next sample handed to the device, `ack` = last flushed epoch, `sent` = frames handed to the
/// device. `hist` = the last device buffers: (`sent` before it, `d` of its first sample, frames in it). The sample
/// heard now is looked up there by its place in the hand-over stream, so queued silence (pause, underrun) holds the
/// clock only while it plays.
#[derive(Default)]
struct Play {
    base: u64,
    d: u64,
    ack: u32,
    sent: u64,
    hist: [(u64, u64, u64); HIST],
    n: usize,
}

impl Play {
    /// Source frame of stream frame `d`: the resampler's output n is at source time n / `out` s.
    fn src(&self, s: &Shared, d: u64) -> u64 {
        self.base + d * s.rate as u64 / s.out as u64
    }

    /// Fills one device buffer; `queued` = seconds until its first sample is heard.
    fn fill(&mut self, s: &Shared, out: &mut [f32], queued: f64) {
        let e = s.seen.load(Acquire);
        if e != self.ack {
            s.r.store(s.fence.load(Relaxed), Relaxed);
            (self.base, self.d, self.ack) = (s.base.load(Relaxed), 0, e);
            // audio from before the seek still in the device reads as the seek target
            self.hist.iter_mut().for_each(|b| (b.1, b.2) = (0, 0));
        }
        let start = self.d;
        if s.paused.load(Relaxed) {
            out.fill(0.0);
        } else {
            let (eof, n) = (s.eof.load(Acquire), s.ring.len());
            let (r, w) = (s.r.load(Relaxed), s.w.load(Acquire));
            let k = (w - r).min(out.len()) / s.ch * s.ch;
            let v = f32::from_bits(s.vol.load(Relaxed));
            for (i, o) in out[..k].iter_mut().enumerate() {
                *o = f32::from_bits(s.ring[(r + i) % n].load(Relaxed)) * v;
            }
            out[k..].fill(0.0);
            s.r.store(r + k, Release);
            // past the end the clock runs on silence; an underrun mid-stream holds it
            self.d += (if eof && r + k == w { out.len() } else { k } / s.ch) as u64;
        }
        self.hist[self.n % HIST] = (self.sent, start, self.d - start);
        self.n += 1;
        // the sample heard now was handed over `queued` before this buffer's first one
        let h = self.sent.saturating_sub((queued * s.out as f64) as u64);
        self.sent += (out.len() / s.ch) as u64;
        // and how many frames follow it without a gap (`on`: from buffer b's start, on through the later buffers
        // while b is full)
        let (mut c, mut run, mut end, mut on) = (0, 0, self.sent, 0);
        for i in 1..=self.n.min(HIST) {
            let b = self.hist[(self.n - i) % HIST];
            on = b.2 + if b.0 + b.2 == end { on } else { 0 };
            c = b.1 + h.saturating_sub(b.0).min(b.2);
            if b.0 <= h {
                run = (b.0 + on).saturating_sub(h);
                break; // else: the device holds more than the history, read its oldest buffer
            }
            end = b.0;
        }
        let (lim, c, at) = (self.src(s, c + run), self.src(s, c), s.t0.elapsed());
        s.clock.store(c, Relaxed);
        s.z.store(
            (c as f64 - at.as_secs_f64() * s.rate as f64).to_bits(),
            Relaxed,
        );
        s.lim.store(lim, Release);
        // after the clock: a reader that sees the ack sees the clock of the seek it acknowledges (`Clock::get`)
        s.ack.store(e, Release);
    }
}

/// Seconds of source audio heard so far: frames the device consumed, minus what is still queued in it; between
/// device buffers it runs on wall time while the audio handed over plays on.
#[derive(Clone)]
pub struct Clock(Arc<Shared>);

impl Clock {
    pub fn secs(&self) -> f64 {
        let s = &self.0;
        let lim = s.lim.load(Acquire) as f64;
        let z = f64::from_bits(s.z.load(Relaxed));
        (z + s.t0.elapsed().as_secs_f64() * s.rate as f64).min(lim) / s.rate as f64
    }

    /// `secs`, or None while the last `Player::seek` has not reached the clock yet (a few ms): until then it still
    /// reads the old position. Call it on the thread that seeks.
    pub fn get(&self) -> Option<f64> {
        (self.0.ack.load(Acquire) == self.0.req.load(Relaxed)).then(|| self.secs())
    }
}

/// The output device with this id (`cpal::DeviceId` as text, as the app's settings keep it from
/// `output_devices`), else the system default. An id lists the devices (ALSA: every hint and card): resolve it when
/// the choice changes and keep the device, never per open. macOS: the device kept names it while it is connected
/// (CoreAudio's object id); the app's settings look a gone one up again.
pub fn device(id: Option<&str>) -> Option<cpal::Device> {
    let h = cpal::default_host();
    // an exact match: cpal 0.18's device_by_id rewrites ALSA's `sysdefault:CARD=x` to `...,DEV=0`, which no listed
    // device has
    id.and_then(|s| {
        let id = Some(s.parse().ok()?);
        h.output_devices().ok()?.find(|d| d.id().ok() == id)
    })
    .or_else(|| h.default_output_device())
}

/// Plays the first AAC track of an MP4 on an output device ([`Player::open`]: the default), on two channels
/// ([`Aac::stereo`]). Starts paused.
pub struct Player {
    sh: Arc<Shared>,
    th: Option<thread::JoinHandle<()>>,
    _stream: Option<cpal::Stream>,
    pub duration: f64,
}

impl Player {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Player> {
        Player::open_on(path, None)
    }

    /// [`Player::open`] on output device `dev` (from [`device`]; None: the default), in the format [`Conv::on`] picks
    /// for two channels. A stream that fails to build or start comes back as an `io::Error` holding the `cpal::Error`
    /// (`get_ref`); file, track, decoder and missing device errors do not (the app's `player::lost` tells them apart by
    /// it).
    pub fn open_on(path: impl AsRef<Path>, dev: Option<cpal::Device>) -> io::Result<Player> {
        let mp4 = Mp4::open(path)?;
        let t = mp4
            .tracks
            .iter()
            .position(|t| matches!(t.codec, Codec::Aac { .. }))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no AAC track"))?;
        let aac = Aac::of(&mp4.tracks[t])?;
        let duration = mp4.tracks[t].secs();
        let dev = (dev.or_else(|| cpal::default_host().default_output_device()))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no audio output device"))?;
        // `feed` hands over `Aac::stereo`: a mono track too
        let cv = Conv::on(&dev, aac.rate, CH)?;
        let sh = Shared::new(aac.rate, cv.rate, cv.ch);
        let cfg = cpal::StreamConfig {
            channels: cv.ch,
            sample_rate: cv.rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let (s, mut p) = (sh.clone(), Play::default());
        let cb = move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
            // the stand-in has the clock: a stream that comes back must not move it too
            if s.dead.load(Relaxed) {
                return out.fill(0.0);
            }
            let ts = info.timestamp();
            p.fill(
                &s,
                out,
                ts.playback.duration_since(ts.callback).as_secs_f64(),
            );
        };
        let d = sh.clone();
        let lost = move |e: cpal::Error| {
            eprintln!("audio output: {e}");
            d.lost(&e)
        };
        let stream = dev.build_output_stream(cfg, cb, lost, None).map_err(err)?;
        stream.play().map_err(err)?;
        let s = sh.clone();
        let th = thread::Builder::new()
            .name("audio decode".into())
            .spawn(move || feed(&s, &mp4, t, aac, cv))?;
        Ok(Player {
            sh,
            th: Some(th),
            _stream: Some(stream),
            duration,
        })
    }

    /// The same controls and clock without sound, for files without audio or without an output device: a thread
    /// stands in for the device and feeds it silence at wall-clock pace.
    pub fn silent(duration: f64) -> Player {
        let sh = Shared::new(48000, 48000, 1);
        sh.eof.store(true, Relaxed); // an empty ring at the end: the clock runs on silence
        let s = sh.clone();
        let th = thread::Builder::new()
            .name("silent clock".into())
            .spawn(move || tick(&s, true))
            .ok();
        Player {
            sh,
            th,
            _stream: None,
            duration,
        }
    }

    pub fn play(&self) {
        self.sh.paused.store(false, Relaxed)
    }

    pub fn pause(&self) {
        self.sh.paused.store(true, Relaxed)
    }

    pub fn seek(&self, secs: f64) {
        self.sh.target.store(
            (secs.max(0.0) * self.sh.rate as f64).round() as u64,
            Relaxed,
        );
        self.sh.req.fetch_add(1, Release);
    }

    pub fn volume(&self, v: f32) {
        self.sh.vol.store(v.to_bits(), Relaxed)
    }

    pub fn clock(&self) -> Clock {
        Clock(self.sh.clone())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.sh.quit.store(true, Relaxed);
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
        // after the stream: its error callback can't start one any more
        drop(self._stream.take());
        let st = self
            .sh
            .stand
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(t) = st {
            let _ = t.join();
        }
    }
}

/// Decode thread: keeps the ring full, restarts on seek requests. A packet, on two channels ([`Aac::stereo`]), goes
/// through `cv` and waits for room.
fn feed(s: &Shared, mp4: &Mp4, t: usize, mut aac: Aac, mut cv: Conv) {
    debug_assert_eq!(
        cv.rs.ch, CH as usize,
        "a stream picked for other than `Aac::stereo`"
    );
    let (tr, len) = (&mp4.tracks[t], s.ring.len());
    let (ts, rate, ch) = (tr.timescale as u64, s.rate as u64, CH as usize);
    let (mut i, mut skip, mut cur, mut buf) = (0, 0u64, 0u32, vec![]);
    // the packet for the ring; whether the resampler's last frames followed the last one
    let (mut o, mut tail) = (vec![], false);
    let zero = vec![0f32; 2048 * ch]; // the most one packet holds
    let nap = |ms| thread::sleep(Duration::from_millis(ms));
    while !s.quit.load(Relaxed) {
        let e = s.req.load(Acquire);
        if e != cur {
            let f = s.target.load(Relaxed);
            // restart one packet before the one holding frame f: the decoder needs the previous MDCT half
            i = tr.at((f * ts / rate) as i64).saturating_sub(1);
            skip = f.saturating_sub(
                tr.samples
                    .get(i)
                    .map_or(0, |x| x.dts.max(0) as u64 * rate / ts),
            );
            s.eof.store(false, Relaxed);
            s.base.store(f, Relaxed);
            s.fence.store(s.w.load(Relaxed), Relaxed);
            s.seen.store(e, Release);
            while s.ack.load(Acquire) != e && !s.quit.load(Relaxed) {
                nap(1);
            }
            aac.reset();
            cv.reset();
            (cur, tail) = (e, false);
            o.clear();
            continue;
        }
        if o.is_empty() {
            if i >= tr.samples.len() {
                if !tail {
                    cv.finish(&mut o);
                    tail = true;
                    continue;
                }
                s.eof.store(true, Release);
                nap(10);
                continue;
            }
            i += 1;
            let x = tr.samples[i - 1];
            // a packet that fails to read or decode becomes silence of its duration: the clock keeps source time
            let n = ((x.dur as u64 * rate / ts) as usize * ch).min(zero.len());
            let pcm = match mp4.read(&x, &mut buf) {
                Ok(()) => aac.stereo(&buf).unwrap_or(&zero[..n]),
                Err(_) => &zero[..n],
            };
            let d = (skip as usize * ch).min(pcm.len());
            skip -= (d / ch) as u64;
            cv.run(&pcm[d..], &mut o);
        }
        let w = s.w.load(Relaxed);
        // saturating: a dead stream's stand-in may take an acknowledged seek's fence again, `r` a buffer back (`tick`)
        if len.saturating_sub(w - s.r.load(Acquire)) < o.len() {
            nap(5);
            continue;
        }
        for (k, x) in o.iter().enumerate() {
            s.ring[(w + k) % len].store(x.to_bits(), Relaxed);
        }
        s.w.store(w + o.len(), Release);
        o.clear();
    }
}

/// The silent player's device: takes seek requests (the decode thread's part, when `seeks`) and fills silence for the
/// wall time that passed (the callback's part). A dead stream's stand-in has a decode thread for the seeks.
fn tick(s: &Shared, seeks: bool) {
    // buffers of up to 960 frames: `due` and `done` count frames, `fill` takes the stream's samples
    let (mut p, mut out, mut cur) = (Play::default(), vec![0f32; 960 * s.ch], 0);
    let (t0, mut done, mut wait) = (Instant::now(), 0u64, !seeks);
    while !s.quit.load(Relaxed) {
        let e = s.req.load(Acquire);
        if seeks && e != cur {
            s.base.store(s.target.load(Relaxed), Relaxed);
            s.seen.store(e, Release);
            cur = e;
        }
        let due = (t0.elapsed().as_secs_f64() * s.out as f64) as u64;
        // the stand-in starts on the seek `Shared::lost` left pending: until the decode thread takes it, the fence and
        // base are an older seek's (`r` would go back laps behind `w`), so it waits, that time uncounted. Not once the
        // seek is acknowledged (by a callback still running as the stream died): no restart comes then, and the first
        // buffer takes that seek's fence and base again: `r` (`feed`'s room allows it) and the clock (`Clock::get`
        // too: the seek is acknowledged) step back once, by up to that callback's last buffer
        let a = s.ack.load(Acquire);
        wait = wait && s.seen.load(Acquire) == a && a != e;
        if wait {
            done = due;
        }
        while done < due {
            let n = ((due - done) as usize).min(out.len() / s.ch);
            p.fill(s, &mut out[..n * s.ch], 0.0);
            done += n as u64;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{fixtures, m4a, samples};
    use std::time::Instant;

    /// SNR (dB) of `x` against `r` per channel, `ch` interleaved.
    fn snrs(r: &[f32], x: &[f32], ch: usize) -> Vec<f64> {
        let one = |c| {
            let (r, x) = (r.iter().skip(c).step_by(ch), x.iter().skip(c).step_by(ch));
            let (s, n) = r.zip(x).fold((0f64, 0f64), |(s, n), (&a, &b)| {
                (s + (a as f64).powi(2), n + (a as f64 - b as f64).powi(2))
            });
            10.0 * (s / n.max(1e-300)).log10()
        };
        (0..ch).map(one).collect()
    }

    /// Whole AAC track through our demuxer and decoder (any channel count), and FFmpeg's decode of every packet of the
    /// same file (its edit list ignored, as ours ignores it: X5 audio has none, some X6 originals' cut 3 frames); the
    /// channel count.
    fn decode_both(name: &str) -> (Vec<f32>, Vec<f32>, usize) {
        let p = samples().unwrap().join(name);
        let m = Mp4::open(&p).unwrap();
        let t = m
            .tracks
            .iter()
            .find(|t| matches!(t.codec, Codec::Aac { .. }))
            .unwrap();
        let Codec::Aac { asc, .. } = &t.codec else {
            unreachable!()
        };
        let mut a = Aac::new(asc).unwrap();
        let (mut ours, mut b) = (vec![], vec![]);
        let t0 = Instant::now();
        for s in &t.samples {
            m.read(s, &mut b).unwrap();
            ours.extend_from_slice(a.decode(&b).unwrap());
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        // through a pipe: tests decode the same file at the same time, a shared output file raced
        let o = std::process::Command::new("ffmpeg")
            .args(["-ignore_editlist", "1"])
            .args(["-v", "error", "-i", p.to_str().unwrap()])
            .args(["-map", "0:a:0", "-f", "f32le", "-"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let r: Vec<f32> = o
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        let secs = ours.len() as f64 / a.ch as f64 / a.rate as f64;
        println!(
            "{name}: {} samples ({} ch, {} Hz) in {ms:.1} ms ({:.2} ms per s), ffmpeg {} samples",
            ours.len(),
            a.ch,
            a.rate,
            ms / secs,
            r.len()
        );
        (ours, r, a.ch as usize)
    }

    /// Our decode against FFmpeg's, per channel (the X5's 360° audio has channels about 20 dB apart: one SNR over all
    /// would hide a bad quiet one). The X5's 2-channel recordings (v635, v627, v001) and 4-channel ones (360° audio:
    /// v718, its proxy, v722); a file not in `X5_SAMPLES` is skipped.
    #[test]
    fn ambix_front_stereo_decode() {
        let mut cv = Conv::new(48000, 4, 48000, 2).unwrap();
        let mut out = vec![];
        // W alone is centred; +Y is left; +X is forward and centred.
        cv.run(&[1.0, 0.0, 0.0, 0.0], &mut out);
        assert_eq!(out, [0.5, 0.5]);
        out.clear();
        cv.run(&[0.0, 1.0, 0.0, 0.0], &mut out);
        assert!((out[0] - 0.353_553_4).abs() < 1e-6);
        assert!((out[1] + 0.353_553_4).abs() < 1e-6);
        out.clear();
        cv.run(&[0.0, 0.0, 0.0, 1.0], &mut out);
        assert_eq!(out, [0.5, 0.5]);
    }

    #[test]
    fn aac_matches_ffmpeg() {
        let Some(d) = samples() else { return };
        let rows = [
            ("v635.insv", 2, None),
            ("v635.lrv", 2, None),
            ("v627.insv", 2, None),
            ("v001.insv", 2, None),
            ("v718.insv", 4, Some(427008)),
            ("v718.lrv", 4, Some(427008)),
            ("v722.insv", 4, None),
        ];
        for (name, n, frames) in rows {
            if !d.join(name).exists() {
                eprintln!("{name}: not in X5_SAMPLES: skipped");
                continue;
            }
            let (ours, r, ch) = decode_both(name);
            assert_eq!(ours.len(), r.len(), "{name}");
            assert_eq!(ch, n, "{name}");
            if let Some(f) = frames {
                assert_eq!(ours.len(), f * ch, "{name}");
            }
            let s = snrs(&r, &ours, ch);
            println!("{name}: SNR {s:.1?} dB");
            assert!(s.iter().all(|&s| s > 120.0), "{name}");
        }
    }

    /// The decode thread and the device-callback logic, without a device: seek, sample-accurate restart, clock,
    /// running past the end.
    #[test]
    fn ring_seek_and_clock() {
        let Some(d) = samples() else { return };
        let (full, ..) = decode_both("v635.insv");
        let m = Mp4::open(d.join("v635.insv")).unwrap();
        let Codec::Aac { asc, .. } = &m.tracks[2].codec else {
            panic!()
        };
        let sh = Shared::new(48000, 48000, 2);
        sh.paused.store(false, Relaxed);
        let (s, a) = (sh.clone(), Aac::new(asc).unwrap());
        let cv = Conv::new(48000, 2, 48000, 2).unwrap();
        let th = thread::spawn(move || feed(&s, &m, 2, a, cv));
        let mut p = Play::default();
        let mut out = vec![0f32; 960];
        let mut epoch = 0;
        for (secs, want) in [(2.0, 48000), (0.5, 24000), (3.1234, 30000), (5.7, 4000)] {
            let f = (secs * 48000f64).round() as u64;
            sh.target.store(f, Relaxed);
            sh.req.fetch_add(1, Release);
            epoch += 1;
            while p.ack != epoch {
                p.fill(&sh, &mut out, 0.0);
            }
            let mut got = vec![];
            let end = full.len() / 2;
            let want = want.min(end - f as usize);
            while got.len() < want * 2 {
                let t0 = Instant::now();
                while sh.w.load(Acquire) - sh.r.load(Acquire) < out.len() && !sh.eof.load(Acquire) {
                    assert!(t0.elapsed().as_secs() < 5, "decoder stalled");
                    thread::yield_now();
                }
                let n = (sh.w.load(Acquire) - sh.r.load(Acquire))
                    .min(out.len())
                    .min(want * 2 - got.len());
                p.fill(&sh, &mut out[..n], 0.0);
                got.extend_from_slice(&out[..n]);
            }
            let r = &full[f as usize * 2..][..got.len()];
            // one packet of pre-roll makes the restart bit-identical to a continuous decode
            let exact = got.iter().zip(r).filter(|(a, b)| a == b).count();
            let clock = sh.clock.load(Relaxed);
            println!(
                "seek {secs} s: {want} frames, {exact}/{} samples identical, clock {clock}",
                got.len()
            );
            assert_eq!(exact, got.len(), "seek {secs}");
            assert_eq!(p.src(&sh, p.d), f + want as u64);
            assert!(clock >= f && clock < p.src(&sh, p.d));
        }
        // past the end the clock keeps running on silence
        while !sh.eof.load(Acquire) {
            thread::yield_now();
        }
        let pos = p.src(&sh, p.d);
        for _ in 0..10 {
            p.fill(&sh, &mut out, 0.0);
        }
        assert_eq!(p.src(&sh, p.d), pos + 10 * 480);
        assert!(out.iter().all(|&x| x == 0.0));
        sh.quit.store(true, Relaxed);
        th.join().unwrap();
    }

    /// Queued silence (pause, the gap before resumed audio) holds the clock only while it plays: no lag behind the
    /// last sample while paused, no step back on resume.
    #[test]
    fn clock_counts_queued_silence() {
        let sh = Shared::new(48000, 48000, 2);
        sh.w.store(RING, Release); // a ring full of (silent) audio
        sh.paused.store(false, Relaxed);
        let (mut p, mut out) = (Play::default(), vec![0f32; 960]);
        // 1440 frames = 3 device buffers queued ahead of each new one
        let mut tick = |p: &mut Play| {
            p.fill(&sh, &mut out, 0.03);
            sh.clock.load(Relaxed)
        };
        let mut c = vec![];
        for _ in 0..20 {
            c.push(tick(&mut p));
        }
        assert_eq!(
            *c.last().unwrap(),
            p.src(&sh, p.d) - 480 - 1440,
            "heard = handed over − queued"
        );
        let at = p.src(&sh, p.d);
        sh.paused.store(true, Relaxed);
        let pause: Vec<_> = (0..6).map(|_| tick(&mut p)).collect();
        sh.paused.store(false, Relaxed);
        let play: Vec<_> = (0..6).map(|_| tick(&mut p)).collect();
        println!("pause at {at}: {pause:?}, resume: {play:?}");
        assert_eq!(pause, [at - 1440, at - 960, at - 480, at, at, at]);
        assert_eq!(play, [at, at, at, at, at + 480, at + 960]);
        c.extend(pause.iter().chain(&play));
        assert!(c.windows(2).all(|w| w[0] <= w[1]));
    }

    /// On a stream at another rate and channel count (48 kHz audio on a 44.1 kHz mono device) the clock still counts
    /// source frames: it lands on a seek target and reads what a 48 kHz stereo stream reads after the same time, the
    /// device's queue included.
    #[test]
    fn clock_resampled() {
        let (a, b) = (Shared::new(48000, 48000, 2), Shared::new(48000, 44100, 1));
        let (mut pa, mut pb) = (Play::default(), Play::default());
        for s in [&a, &b] {
            s.w.store(s.ring.len(), Release); // a ring full of (silent) audio
            s.paused.store(false, Relaxed);
            // a seek to 2 s, as the decode thread takes it
            s.base.store(96000, Relaxed);
            s.req.store(1, Relaxed);
            s.seen.store(1, Release);
        }
        // 10 ms buffers, 1/32 s queued in the device
        let (mut oa, mut ob, mut c) = (vec![0f32; 2 * 480], vec![0f32; 441], vec![]);
        let mut t = Instant::now();
        for _ in 0..50 {
            t = Instant::now();
            pa.fill(&a, &mut oa, 0.03125);
            pb.fill(&b, &mut ob, 0.03125);
            c.push((a.clock.load(Relaxed), b.clock.load(Relaxed)));
        }
        println!("48 kHz stereo, 44.1 kHz mono: {:?} … {:?}", &c[..5], c[49]);
        assert_eq!(c[0], (96000, 96000), "the seek target");
        assert!(c.iter().all(|(x, y)| x.abs_diff(*y) <= 1), "{c:?}");
        assert_eq!(pb.src(&b, pb.d), 96000 + 50 * 480);
        // read after the last buffer: on from it by the wall time since, at most
        let g = Clock(b.clone()).get().unwrap() * 48000.0 - c[49].1 as f64;
        assert!(
            (0.0..=t.elapsed().as_secs_f64() * 48000.0).contains(&g),
            "{g}"
        );
    }

    /// Between device buffers the clock runs on wall time up to the end of the audio handed over, and holds there;
    /// paused, the audio before the pause plays out and the clock stops at its end.
    #[test]
    fn clock_runs_between_buffers() {
        let sh = Shared::new(48000, 48000, 2);
        sh.w.store(RING, Release); // a ring full of (silent) audio
        sh.paused.store(false, Relaxed);
        let (mut p, mut out, c) = (Play::default(), vec![0f32; 960], Clock(sh.clone()));
        // 10 ms buffers, 3 queued ahead of each new one
        for _ in 0..10 {
            p.fill(&sh, &mut out, 0.03);
        }
        let t = Instant::now();
        p.fill(&sh, &mut out, 0.03);
        let (c0, end) = (sh.clock.load(Relaxed) as f64, p.src(&sh, p.d) as f64);
        thread::sleep(Duration::from_millis(5));
        let a = c.secs() * 48000.0 - c0;
        let wall = t.elapsed().as_secs_f64() * 48000.0;
        thread::sleep(Duration::from_millis(60));
        let b = c.secs();
        println!(
            "buffer at {c0}: +{a:.1} frames in at most {wall:.1}, then {b} s (handed over to {end})"
        );
        assert_eq!(end - c0, 1920.0, "this buffer and 3 queued");
        assert!(a >= 240.0 && a <= wall, "{a} frames after 5 ms");
        assert_eq!(
            b,
            end / 48000.0,
            "holds at the end of the audio handed over"
        );
        sh.paused.store(true, Relaxed);
        for _ in 0..6 {
            p.fill(&sh, &mut out, 0.03);
            assert!(c.secs() <= end / 48000.0);
        }
        thread::sleep(Duration::from_millis(20));
        assert_eq!(c.secs(), end / 48000.0, "paused");
    }

    /// 3 s of two tones, 48 kHz stereo AAC, made with the ffmpeg CLI as `tones-<tag>-<pid>.m4a` in the fixtures (the
    /// caller removes it); None without ffmpeg.
    fn tones(tag: &str) -> Option<std::path::PathBuf> {
        let f = fixtures().join(format!("tones-{tag}-{}.m4a", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("aevalsrc=sin(2*PI*1000*t)/2|sin(2*PI*1500*t)/2:s=48000:d=3")
            // no PNS: its noise after a decoder restart is not a continuous decode's
            .args(["-c:a", "aac", "-aac_pns", "0"])
            .arg(&f)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("ffmpeg could not make the tones: skipped");
        }
        made.then_some(f)
    }

    /// The decode thread for a stream at another rate and channel count (48 kHz stereo AAC on a 44.1 kHz mono device):
    /// from a seek it hands over the track's decode from the target resampled and mixed down, bit-exact to its last
    /// frames; the clock starts on the target and ends on the track's last frame. The track: `tones` (skipped without
    /// ffmpeg).
    #[test]
    fn feed_resampled() {
        let Some(f) = tones("resampled") else { return };
        let m = Mp4::open(&f).unwrap();
        let Codec::Aac { asc, .. } = &m.tracks[0].codec else {
            panic!()
        };
        let (mut a, mut full, mut b) = (Aac::new(asc).unwrap(), vec![], vec![]);
        for s in &m.tracks[0].samples {
            m.read(s, &mut b).unwrap();
            full.extend_from_slice(a.decode(&b).unwrap());
        }
        let (f0, mut want) = (30000, vec![]);
        let mut cv = Conv::new(48000, 2, 44100, 1).unwrap();
        cv.run(&full[2 * f0..], &mut want);
        cv.finish(&mut want);
        let sh = Shared::new(48000, 44100, 1);
        sh.paused.store(false, Relaxed);
        let (s, a) = (sh.clone(), Aac::new(asc).unwrap());
        let cv = Conv::new(48000, 2, 44100, 1).unwrap();
        let th = thread::spawn(move || feed(&s, &m, 0, a, cv));
        sh.target.store(f0 as u64, Relaxed);
        sh.req.fetch_add(1, Release);
        let (mut p, mut out, mut got) = (Play::default(), vec![0f32; 441], vec![]);
        while p.ack != 1 {
            p.fill(&sh, &mut out, 0.0);
        }
        let c0 = sh.clock.load(Relaxed);
        loop {
            let t0 = Instant::now();
            while sh.w.load(Acquire) - sh.r.load(Acquire) < out.len() && !sh.eof.load(Acquire) {
                assert!(t0.elapsed().as_secs() < 5, "decoder stalled");
                thread::yield_now();
            }
            let n = (sh.w.load(Acquire) - sh.r.load(Acquire)).min(out.len());
            if n == 0 {
                break; // the end, all of it heard
            }
            p.fill(&sh, &mut out[..n], 0.0);
            got.extend_from_slice(&out[..n]);
        }
        sh.quit.store(true, Relaxed);
        th.join().unwrap();
        std::fs::remove_file(&f).unwrap();
        let (end, last) = (p.src(&sh, p.d), full.len() as u64 / 2);
        println!(
            "from frame {f0}: {} of {} frames as resampled alone, clock {c0} → {end} (track {last})",
            got.iter().zip(&want).filter(|(a, b)| a == b).count(),
            want.len()
        );
        assert_eq!(c0, f0 as u64, "the seek target");
        assert!(got == want, "not the decode resampled");
        // the stream's last frame is at most one source frame after the track's
        assert!((last..=last + 1).contains(&end), "ends at {end}");
    }

    /// What the decode thread hands over from a seek to frame `f0` to the end of the first track of `m`, its decoder
    /// made as `Player::open_on` makes it (`Aac::of`), on a stream of `out` Hz and `och` channels.
    fn fed(m: Mp4, f0: u64, out: u32, och: u16) -> Vec<f32> {
        let a = Aac::of(&m.tracks[0]).unwrap();
        let sh = Shared::new(48000, out, och);
        sh.paused.store(false, Relaxed);
        let (s, cv) = (sh.clone(), Conv::new(48000, CH, out, och).unwrap());
        let th = thread::spawn(move || feed(&s, &m, 0, a, cv));
        sh.target.store(f0, Relaxed);
        sh.req.fetch_add(1, Release);
        let (mut p, mut o, mut got) = (Play::default(), vec![0f32; 480 * och as usize], vec![]);
        while p.ack != 1 {
            p.fill(&sh, &mut o, 0.0);
        }
        loop {
            let t0 = Instant::now();
            while sh.w.load(Acquire) - sh.r.load(Acquire) < o.len() && !sh.eof.load(Acquire) {
                assert!(t0.elapsed().as_secs() < 5, "decoder stalled");
                thread::yield_now();
            }
            let n = (sh.w.load(Acquire) - sh.r.load(Acquire)).min(o.len());
            if n == 0 {
                break; // the end, all of it heard
            }
            p.fill(&sh, &mut o[..n], 0.0);
            got.extend_from_slice(&o[..n]);
        }
        sh.quit.store(true, Relaxed);
        th.join().unwrap();
        got
    }

    /// The decode thread hears a track on two channels (`Aac::stereo`): a mono track on both sides, a stereo one as it
    /// is, 360° audio (four channels) as W, its first, on both sides at the X5's gain, from a seek to the end bit-exact
    /// with the decoder's planes. A mono track on a 44.1 kHz stream of one or of
    /// two channels (macOS: a device's own format) plays as it did when the decode thread handed over its one channel
    /// (`Conv` from one channel), sample for sample. The tracks: the workspace encoder's.
    #[test]
    fn feed_on_two() {
        let f0 = 30000;
        for ch in [1, 2, 4] {
            let f = fixtures().join(format!("feed-{ch}-{}.m4a", std::process::id()));
            let asc = m4a(&f, ch);
            let m = Mp4::open(&f).unwrap();
            let (mut a, mut b, mut planes) = (Aac::new(&asc).unwrap(), vec![], vec![]);
            for s in &m.tracks[0].samples {
                m.read(s, &mut b).unwrap();
                planes.extend_from_slice(a.decode(&b).unwrap());
            }
            let c = ch as usize;
            let two: Vec<f32> = planes
                .chunks_exact(c)
                .flat_map(|f| match c {
                    4 => [foa::X5.w * f[0]; 2],
                    _ => [f[0], f[c - 1]],
                })
                .collect();
            let got = fed(Mp4::open(&f).unwrap(), f0, 48000, 2);
            let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            println!(
                "{ch} channel(s): {} frames from {f0}, peak {:.3}",
                got.len() / 2,
                got.iter().fold(0f32, |a, x| a.max(x.abs()))
            );
            assert_eq!(bits(&got), bits(&two[2 * f0 as usize..]), "{ch} channel(s)");
            assert!(got.iter().any(|x| x.abs() > 0.1), "{ch} channel(s): silent");
            if ch == 1 {
                for och in [1, 2] {
                    let mut was = vec![];
                    let mut cv = Conv::new(48000, 1, 44100, och).unwrap();
                    cv.run(&planes[f0 as usize..], &mut was);
                    cv.finish(&mut was);
                    let now = fed(Mp4::open(&f).unwrap(), f0, 44100, och);
                    println!("mono on a 44.1 kHz stream of {och}: {} samples", now.len());
                    assert_eq!(
                        bits(&now),
                        bits(&was),
                        "mono on {och} channel(s) at 44.1 kHz"
                    );
                }
            }
            std::fs::remove_file(&f).unwrap();
        }
    }

    /// A track the decoder refuses (a layout in a PCE) fails `Player::open_on` with `Aac::new`'s kind and text, no
    /// stream error (the app's player plays the silent clock).
    #[test]
    fn open_refuses_pce() {
        let f = fixtures().join(format!("open-pce-{}.m4a", std::process::id()));
        let asc = m4a(&f, 0);
        let e = Player::open_on(&f, None).err().unwrap();
        std::fs::remove_file(&f).unwrap();
        let n = Aac::new(&asc).err().unwrap();
        println!("a PCE: {e}");
        assert_eq!((e.kind(), e.to_string()), (n.kind(), n.to_string()));
        assert!(e.get_ref().is_none_or(|x| !x.is::<cpal::Error>()));
    }

    /// A packet that fails to decode becomes silence of its length: everything after it plays at its source time.
    #[test]
    fn bad_packet_keeps_time() {
        use std::io::{Seek, Write};
        let Some(d) = samples() else { return };
        let (full, ..) = decode_both("v635.lrv");
        let bad = fixtures().join("bad_packet.lrv");
        std::fs::copy(d.join("v635.lrv"), &bad).unwrap();
        let m = Mp4::open(&bad).unwrap();
        let (k, s) = (100, m.tracks[1].samples[100]);
        // all zero: symphonia rejects it (all 0xff would decode as an empty frame)
        let mut f = std::fs::OpenOptions::new().write(true).open(&bad).unwrap();
        f.seek(io::SeekFrom::Start(s.off)).unwrap();
        f.write_all(&vec![0; s.size as usize]).unwrap();
        let Codec::Aac { asc, .. } = &m.tracks[1].codec else {
            panic!()
        };
        let mut b = vec![];
        m.read(&s, &mut b).unwrap();
        assert!(
            Aac::new(asc).unwrap().decode(&b).is_err(),
            "corrupt packet decodes"
        );
        let sh = Shared::new(48000, 48000, 2);
        sh.paused.store(false, Relaxed);
        let (s2, a) = (sh.clone(), Aac::new(asc).unwrap());
        let cv = Conv::new(48000, 2, 48000, 2).unwrap();
        let th = thread::spawn(move || feed(&s2, &m, 1, a, cv));
        let (mut p, mut out, mut got) = (Play::default(), vec![0f32; 960], vec![]);
        loop {
            let eof = sh.eof.load(Acquire);
            let n = (sh.w.load(Acquire) - sh.r.load(Acquire)).min(out.len());
            if n == 0 && eof {
                break;
            }
            p.fill(&sh, &mut out[..n], 0.0);
            got.extend_from_slice(&out[..n]);
        }
        sh.quit.store(true, Relaxed);
        th.join().unwrap();
        // the bad packet is silence; the next one decodes without its overlap half, after that it is bit-exact
        let (a, z) = (k * 2048, (k + 2) * 2048);
        let same = |r: std::ops::Range<usize>| got[r.clone()] == full[r];
        println!(
            "{} / {} samples; packet {k} silent: {}; exact before {a} and from {z}",
            got.len(),
            full.len(),
            got[a..a + 2048].iter().all(|&x| x == 0.0)
        );
        assert_eq!(got.len(), full.len());
        assert!(got[a..a + 2048].iter().all(|&x| x == 0.0));
        assert!(same(0..a) && same(z..full.len()));
    }

    /// A stream that stops for good (its device unplugged) leaves the clock to the stand-in: it goes on from where it
    /// stood at wall-clock pace whatever the stream's channel count (stereo is the usual one; mono; four, which no
    /// stream has today), and a later seek still completes. An error that leaves the stream running changes nothing.
    #[test]
    fn stream_lost() {
        for ch in [2, 1, 4] {
            stream_lost_on(ch);
        }
    }

    fn stream_lost_on(ch: u16) {
        let sh = Shared::new(48000, 48000, ch);
        sh.eof.store(true, Relaxed); // an empty ring at the end: the clock runs on silence
        sh.paused.store(false, Relaxed);
        // the decode thread's part of a seek
        let (s, quit) = (sh.clone(), Arc::new(AtomicBool::new(false)));
        let q = quit.clone();
        let feed = thread::spawn(move || {
            let mut cur = 0;
            while !q.load(Relaxed) {
                let e = s.req.load(Acquire);
                if e != cur {
                    s.base.store(s.target.load(Relaxed), Relaxed);
                    s.fence.store(s.w.load(Relaxed), Relaxed);
                    s.seen.store(e, Release);
                    cur = e;
                }
                thread::sleep(Duration::from_millis(1));
            }
        });
        sh.clock.store(48000, Relaxed);
        let c = Clock(sh.clone());
        sh.lost(&cpal::ErrorKind::DeviceChanged.into());
        assert!(!sh.dead.load(Relaxed) && sh.stand.lock().unwrap().is_none());
        let t0 = Instant::now();
        sh.lost(&cpal::ErrorKind::DeviceNotAvailable.into());
        let wait = |want: &dyn Fn(f64) -> bool| {
            let t = Instant::now();
            loop {
                if let Some(v) = c.get().filter(|&v| want(v)) {
                    return v;
                }
                assert!(
                    t.elapsed() < Duration::from_secs(2),
                    "clock stuck at {}",
                    c.secs()
                );
                thread::sleep(Duration::from_millis(5));
            }
        };
        thread::sleep(Duration::from_millis(300));
        let a = wait(&|v| v > 1.0);
        let wall = t0.elapsed().as_secs_f64();
        let player = Player {
            sh: sh.clone(),
            th: None,
            _stream: None,
            duration: 10.0,
        };
        player.seek(5.0);
        let b = wait(&|v| v >= 5.0);
        println!(
            "{ch} ch: clock 1.0 → {a:.3} s over {wall:.3} s wall after the stream was lost; seek 5 → {b:.3}"
        );
        assert!(
            (a - 1.0 - wall).abs() < 0.05,
            "{ch} ch: clock {a} after {wall} s"
        );
        assert!(b < 5.1, "{ch} ch: {b}");
        drop(player);
        quit.store(true, Relaxed);
        feed.join().unwrap();
    }

    /// A stream lost after an earlier seek, the decode thread slow to take the stand-in's seek (a slow read, a nap):
    /// the stand-in waits for it, so `r` never goes back to the earlier seek's fence, laps behind `w` (the decode
    /// thread's room, `len − (w − r)`, would underflow), nor the clock to that seek's target.
    #[test]
    fn stream_lost_after_seek() {
        let sh = Shared::new(48000, 48000, 2);
        let len = sh.ring.len();
        // seek 3 to 0 s, taken at w = 0; 10 laps on, the device stood at 10 s with 1000 samples left in the ring
        let (w, r0, c0) = (10 * len, 10 * len - 1000, 480000);
        for a in [&sh.req, &sh.seen, &sh.ack] {
            a.store(3, Relaxed);
        }
        sh.w.store(w, Relaxed);
        sh.r.store(r0, Relaxed);
        sh.clock.store(c0, Relaxed);
        sh.paused.store(false, Relaxed);
        let watch = || {
            let (r, c) = (sh.r.load(Acquire), sh.clock.load(Relaxed));
            assert!(
                r >= r0,
                "r went back to {r}, {:.2} laps behind w",
                (w - r) as f64 / len as f64
            );
            assert!(c >= c0, "clock went back to {c}");
        };
        sh.lost(&cpal::ErrorKind::DeviceNotAvailable.into());
        // the stand-in passes every 2 ms; the decode thread takes the seek 30 ms late
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(30) {
            watch();
            thread::yield_now();
        }
        assert_eq!(sh.req.load(Relaxed), 4, "the stand-in's seek");
        sh.base.store(sh.target.load(Relaxed), Relaxed);
        sh.fence.store(w, Relaxed);
        sh.seen.store(4, Release);
        let c = Clock(sh.clone());
        let v = loop {
            watch();
            if let Some(v) = c.get() {
                break v;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(2),
                "the seek never completed"
            );
            thread::yield_now();
        };
        println!(
            "lost at 10 s after seek 3: the stand-in took seek 4 at {v} s, r {r0} → {}",
            sh.r.load(Acquire)
        );
        assert!((v - 10.0).abs() < 1e-6, "{v}");
        assert_eq!(
            sh.clock.load(Relaxed),
            c0,
            "the seek's target (an empty ring holds it)"
        );
        assert_eq!(sh.r.load(Acquire), w, "the fresh fence");
        drop(Player {
            sh,
            th: None,
            _stream: None,
            duration: 20.0,
        });
    }

    /// A stream lost as a callback still ran, which acknowledged the stand-in's seek before the stand-in's next pass:
    /// no restart comes, and the stand-in goes on (not waiting for one) at wall-clock pace from where the stream
    /// stood; the time it waited is not caught up.
    #[test]
    fn stream_lost_seek_acked() {
        let sh = Shared::new(48000, 48000, 2);
        sh.eof.store(true, Relaxed); // an empty ring at the end: the clock runs on silence
        sh.paused.store(false, Relaxed);
        sh.clock.store(48000, Relaxed);
        let c = Clock(sh.clone());
        sh.lost(&cpal::ErrorKind::DeviceNotAvailable.into());
        assert_eq!(sh.req.load(Relaxed), 1, "the stand-in's seek");
        // the decode thread is 100 ms late: the stand-in waits
        thread::sleep(Duration::from_millis(100));
        assert_eq!(c.get(), None, "the seek is pending");
        // it takes the seek, and the callback still running acknowledges it, both between two of the stand-in's passes
        // (a pass between the two stores would see the restart, and the gate's `ack != req` would go untested)
        let t1 = Instant::now();
        sh.base.store(sh.target.load(Relaxed), Relaxed);
        sh.fence.store(sh.w.load(Relaxed), Relaxed);
        sh.seen.store(1, Release);
        sh.ack.store(1, Release);
        thread::sleep(Duration::from_millis(100));
        let (a, wall) = (c.get().unwrap(), t1.elapsed().as_secs_f64());
        println!(
            "seek 1 acknowledged at 1 s by the dying callback: clock {a:.3} s {wall:.3} s later"
        );
        assert!(a > 1.05, "the stand-in never went on: clock {a}");
        assert!((a - 1.0 - wall).abs() < 0.05, "clock {a} after {wall} s");
        drop(Player {
            sh,
            th: None,
            _stream: None,
            duration: 10.0,
        });
    }

    /// A stand-in that takes the fence of a seek the dying callback acknowledged (`tick`) moves `r` back by up to that
    /// callback's last buffer, the ring maybe full: the decode thread waits for room again (its `len − (w − r)` would
    /// underflow: a panic in debug builds; in release ones it wraps, and the decode thread writes the rest of the
    /// track with no bound). The track: `tones`.
    #[test]
    fn feed_room_r_back() {
        let Some(f) = tones("room") else { return };
        let m = Mp4::open(&f).unwrap();
        let Codec::Aac { asc, .. } = &m.tracks[0].codec else {
            panic!()
        };
        let sh = Shared::new(48000, 48000, 2);
        sh.paused.store(false, Relaxed);
        let (s, a, len) = (sh.clone(), Aac::new(asc).unwrap(), sh.ring.len());
        let cv = Conv::new(48000, 2, 48000, 2).unwrap();
        let th = thread::spawn(move || feed(&s, &m, 0, a, cv));
        let (w, r) = (|| sh.w.load(Acquire), || sh.r.load(Acquire));
        let t0 = Instant::now();
        let late = || {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "the decode thread stalled"
            )
        };
        // seek 1 to 0.5 s: the device's callback (50 ms buffers) acknowledges it and plays one buffer
        sh.target.store(24000, Relaxed);
        sh.req.fetch_add(1, Release);
        let (mut cb, mut out) = (Play::default(), vec![0f32; 4800]);
        while cb.ack != 1 {
            cb.fill(&sh, &mut out, 0.0);
        }
        while w() - r() < out.len() {
            late();
            thread::yield_now();
        }
        cb.fill(&sh, &mut out, 0.0);
        let f0 = sh.fence.load(Relaxed);
        assert_eq!(r(), f0 + out.len());
        // the decode thread fills the ring: no room for one more packet (2048 samples), nothing written for 30 ms
        loop {
            let w0 = w();
            thread::sleep(Duration::from_millis(30));
            if w() == w0 && len - (w0 - r()) < 4096 {
                break;
            }
            late();
        }
        // the stream died; the stand-in's first buffer (2 ms) takes seek 1's fence again
        let mut st = Play::default();
        st.fill(&sh, &mut out[..192], 0.0);
        let w1 = w();
        println!(
            "ring {len}: fence {f0}, callback to {}, stand-in back to {}, w {w1}",
            f0 + 4800,
            r()
        );
        assert!(w1 - r() > len, "r is not back past w − len");
        thread::sleep(Duration::from_millis(30));
        assert!(!th.is_finished(), "the decode thread died");
        assert_eq!(w(), w1, "the decode thread wrote past the ring");
        // the stand-in reads on; the decode thread writes again once r is past w − len, never more than the ring
        while w() == w1 {
            st.fill(&sh, &mut out[..1920], 0.0);
            assert!(w() == w1 || w() - r() <= len, "w {} r {}", w(), r());
            late();
            thread::sleep(Duration::from_millis(1));
        }
        println!("the decode thread wrote again at r {}, w {}", r(), w());
        sh.quit.store(true, Relaxed);
        th.join().unwrap();
        std::fs::remove_file(&f).unwrap();
    }

    /// The silent player's clock: holds at open and while paused, follows wall time while playing, lands exactly on
    /// a seek target.
    #[test]
    fn silent_clock() {
        let p = Player::silent(10.0);
        let c = p.clock();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(c.secs(), 0.0, "paused at open");
        let t0 = Instant::now();
        p.play();
        thread::sleep(Duration::from_millis(300));
        let (a, wall) = (c.secs(), t0.elapsed().as_secs_f64());
        p.pause();
        thread::sleep(Duration::from_millis(20));
        let b = c.secs();
        thread::sleep(Duration::from_millis(100));
        let (b2, s0) = (c.secs(), Instant::now());
        p.seek(3.0);
        // `get` stays None until the seek reaches the clock, then reads the target, never the old position
        let s = loop {
            if let Some(x) = c.get() {
                break x;
            }
            assert!(
                s0.elapsed().as_millis() < 500,
                "seek never reached the clock"
            );
            thread::yield_now();
        };
        thread::sleep(Duration::from_millis(20));
        // wall time from `play`: sleeps overshoot under load, so the paused gap is not 20 ms
        let t1 = Instant::now();
        p.play();
        thread::sleep(Duration::from_millis(200));
        let (s2, sw) = (c.secs(), t1.elapsed().as_secs_f64());
        println!(
            "played {a:.4} s in {wall:.4} s wall; paused {b:.4} → {b2:.4}; seek 3 → {s:.4}, +{sw:.4} s → {s2:.4}"
        );
        assert!((a - wall).abs() < 0.02, "clock {a} vs wall {wall}");
        assert_eq!(b, b2, "paused clock holds");
        assert_eq!(s, 3.0, "seek target");
        assert!((s2 - 3.0 - sw).abs() < 0.02, "after seek {s2}");
    }

    /// Ids resolve as the app's settings keep them; a player opened on a device runs its clock there (paused, at
    /// volume 0: nothing is heard).
    #[test]
    fn plays_on_device() {
        let id = |d: &cpal::Device| d.id().unwrap().to_string();
        let default = cpal::default_host().default_output_device().map(|d| id(&d));
        assert_eq!(device(None).as_ref().map(id), default);
        assert_eq!(
            device(Some("x5desk")).as_ref().map(id),
            default,
            "an id that does not parse"
        );
        assert_eq!(
            device(Some("alsa:x5desk-none")).as_ref().map(id),
            default,
            "no such device"
        );
        let outs: Vec<String> = cpal::default_host()
            .output_devices()
            .unwrap()
            .filter_map(|d| d.id().ok().map(|i| i.to_string()))
            .collect();
        println!("default {default:?}; outputs {outs:?}");
        for o in &outs {
            assert_eq!(&id(&device(Some(o)).unwrap()), o);
        }
        let Some(d) = samples() else { return };
        let f = d.join("v635.insv");
        let Some(def) = default else {
            eprintln!("no default output device: playback not checked");
            return;
        };
        let p = Player::open_on(&f, device(Some(&def))).unwrap();
        p.volume(0.0);
        let (c, t0) = (p.clock(), Instant::now());
        p.seek(2.0);
        let s = loop {
            if let Some(x) = c.get() {
                break x;
            }
            assert!(t0.elapsed().as_millis() < 2000, "the device never ran");
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(s, 2.0);
        // the player is on the device it was given: ALSA's OSS plugin without /dev/dsp does not open
        if outs.iter().any(|o| o == "alsa:oss") && !Path::new("/dev/dsp").exists() {
            assert!(Player::open_on(&f, device(Some("alsa:oss"))).is_err());
        }
    }

    /// A mono track and 360° audio (four channels) open on the default device (paused, at volume 0: nothing is heard)
    /// in the format `Conv::on` picks for `feed`'s two channels: the decode thread takes a seek and fills the ring (a
    /// stream picked for another count trips `feed`'s check; a release build would play it at another speed).
    /// Elsewhere than macOS the stream has two channels at the track's rate; macOS takes the device's own. Skipped
    /// without a device or a stream on it.
    #[test]
    fn opens_on_two() {
        for ch in [1, 4] {
            opens(ch)
        }
    }

    fn opens(tr: u16) {
        let Some(dev) = device(None) else {
            eprintln!("no output device: skipped");
            return;
        };
        let f = fixtures().join(format!("open-{tr}-{}.m4a", std::process::id()));
        m4a(&f, tr);
        let p = match Player::open_on(&f, Some(dev)) {
            Ok(p) => p,
            Err(e) => {
                std::fs::remove_file(&f).unwrap();
                // a default device with no stream to open (ALSA's without a card or sound server) is skipped: the
                // stream's error (`cpal::Error` inside), not the file's, the track's or the decoder's
                if e.get_ref().is_some_and(|x| x.is::<cpal::Error>()) {
                    eprintln!("no usable output stream ({e}): skipped");
                    return;
                }
                panic!("{e}")
            }
        };
        p.volume(0.0);
        let (c, t0) = (p.clock(), Instant::now());
        p.seek(1.0);
        // the seek on the clock, and samples decoded after it in the ring (its fence is the seek's then)
        let ran = loop {
            if let Some(x) = c.get()
                && p.sh.w.load(Acquire) >= p.sh.fence.load(Relaxed) + 4096
            {
                break Some(x);
            }
            if t0.elapsed().as_millis() > 2000 {
                break None;
            }
            thread::sleep(Duration::from_millis(1));
        };
        let (ch, out, alive) = (p.sh.ch, p.sh.out, !p.th.as_ref().unwrap().is_finished());
        drop(p);
        std::fs::remove_file(&f).unwrap();
        println!("{tr} channel(s) on a stream of {out} Hz × {ch}");
        assert_eq!(
            ran,
            Some(1.0),
            "{tr} channel(s): the seek or the samples never came"
        );
        assert!(alive, "the decode thread ended");
        if cfg!(not(target_os = "macos")) {
            assert_eq!((out, ch), (48000, 2));
        }
    }

    #[test]
    #[ignore = "plays 2 s of audio on the default output device (volume 0.1)"]
    fn plays_on_default_device() {
        let Some(d) = samples() else { return };
        let p = Player::open(d.join("v635.insv")).unwrap();
        p.volume(0.1);
        let c = p.clock();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(c.secs(), 0.0, "paused at open");
        let t0 = Instant::now();
        p.play();
        // sample the clock every ms to see its step (≈ the device period) and its rate
        let mut steps = vec![];
        let (mut last, mut first_move) = (0.0, None);
        while t0.elapsed() < Duration::from_millis(1500) {
            let x = c.secs();
            if x != last {
                first_move.get_or_insert(t0.elapsed().as_secs_f64());
                steps.push(x - last);
                last = x;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let (a, wall) = (c.secs(), t0.elapsed().as_secs_f64());
        steps.sort_by(f64::total_cmp);
        let step = steps[steps.len() / 2];
        p.seek(4.0);
        thread::sleep(Duration::from_millis(500));
        let b = c.secs();
        p.pause();
        // the audio still queued in the device plays out first
        thread::sleep(Duration::from_millis(100));
        let c1 = c.secs();
        thread::sleep(Duration::from_millis(300));
        let c2 = c.secs();
        println!(
            "clock {a:.3} s after {wall:.3} s wall (first move at {:.3} s, median step {:.1} ms); seek 4.0 + 0.5 s → {b:.3}; \
             paused {c1:.3} → {c2:.3}",
            first_move.unwrap_or(f64::NAN),
            step * 1e3
        );
        // rate: from the first move on the clock tracks wall time
        let fm = first_move.unwrap();
        assert!(
            (a - (wall - fm)).abs() < 0.05 + step,
            "clock {a} vs {}",
            wall - fm
        );
        assert!((b - 4.5).abs() < 0.15, "after seek {b}");
        assert_eq!(c1, c2, "paused clock holds");
    }
}
