//! The I/O thread's packet framing, the one place where it differs by camera. The X5's packets follow a sync marker,
//! and a message is split into fragments. UCD2 envelopes (the X6 over USB) have no sync marker, carry a CRC and one
//! host counter for every packet that skips 0, and hold a message whole. The USB link's tunnel packets
//! (`Link::http_*`) are still the X5's alone: an X6 download needs them here too.

use crate::{
    Error, Result, ucd2,
    wire::{self, Pkt},
};
use std::{
    borrow::Cow,
    hash::{BuildHasher, RandomState},
    io,
};

pub(crate) enum Framing {
    X5,
    /// the host counter of the last envelope sent (0: none yet)
    Ucd2(u8),
}

impl Framing {
    /// The id before the session's first request. The X5's sync drops what the camera still queued for the last
    /// session; UCD2 has no sync marker, so ids unlike the last session's keep a late answer from completing a request
    /// of this one.
    pub fn first_id(&self) -> u32 {
        match self {
            Framing::X5 => 0,
            Framing::Ucd2(_) => RandomState::new().hash_one(()) as u32 & 0x3fff_ffff,
        }
    }

    /// What opens the session ahead of the first heartbeat: the X5's sync request. UCD2 has none; the first answer
    /// shows that the camera listens (`x6::Session::open` reads the model).
    pub fn hello(&self) -> Option<&'static [u8]> {
        match self {
            Framing::X5 => Some(wire::SYNC),
            Framing::Ucd2(_) => None,
        }
    }

    /// Drops from `rx` what comes before the stream: `true` once the stream starts at `rx[0]` (the byte after the X5's
    /// sync marker; the first UCD2 header, as a previous download may have left part of a packet on the pipe), else
    /// `false`, keeping what may begin a marker split across reads. The X5 answers `Busy` while another client holds it.
    pub fn start(&self, rx: &mut Vec<u8>) -> Result<bool> {
        let (at, keep) = match self {
            Framing::X5 => {
                if rx.windows(wire::BUSY.len()).any(|w| w == wire::BUSY) {
                    return Err(Error::Busy);
                }
                (wire::mark(rx), wire::MARK.len() - 1)
            }
            Framing::Ucd2(_) => (
                rx.windows(ucd2::HEAD.len()).position(|w| w == ucd2::HEAD),
                ucd2::HEAD.len() - 1,
            ),
        };
        match at {
            Some(i) => {
                rx.drain(..i);
                Ok(true)
            }
            None => {
                rx.drain(..rx.len().saturating_sub(keep));
                Ok(false)
            }
        }
    }

    pub fn heartbeat(&mut self) -> Cow<'static, [u8]> {
        match self {
            Framing::X5 => Cow::Borrowed(wire::HB),
            Framing::Ucd2(seq) => Cow::Owned(envelope(seq, ucd2::HEARTBEAT, &[])),
        }
    }

    /// The next whole packet at the start of `b`, and its length; `Err` once the stream lost its framing.
    pub fn next<'a>(&self, b: &'a [u8]) -> std::result::Result<Option<(Pkt<'a>, usize)>, ()> {
        match self {
            Framing::X5 => wire::next(b),
            Framing::Ucd2(_) => ucd2::next(b),
        }
    }

    /// Request `code` with id `id` and `body`, handed to `send` packet by packet (built in `out`): the X5's fragments
    /// of at most [`wire::FRAG`] bytes, the last one marked as the end, or one UCD2 envelope.
    pub fn request(
        &mut self,
        code: u16,
        id: u32,
        body: &[u8],
        out: &mut Vec<u8>,
        mut send: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        match self {
            Framing::X5 => {
                let n = body.len().div_ceil(wire::FRAG).max(1);
                for i in 0..n {
                    out.clear();
                    let part = &body[i * wire::FRAG..((i + 1) * wire::FRAG).min(body.len())];
                    wire::msg(out, code, id, i + 1 == n, part);
                    send(out)?
                }
                Ok(())
            }
            Framing::Ucd2(seq) => {
                out.clear();
                out.extend(wire::message_header(code, id, true));
                out.extend_from_slice(body);
                send(&envelope(seq, ucd2::MESSAGE, out))
            }
        }
    }
}

/// The next envelope of a session whose last one went out with counter `seq`.
fn envelope(seq: &mut u8, kind: u8, payload: &[u8]) -> Vec<u8> {
    *seq = ucd2::next_host_seq(*seq);
    ucd2::encode(kind, *seq, payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each stream's start after stale bytes, its marker split across two reads at every point: the X5's begins past
    /// the sync marker, a UCD2 stream at its first header, which stays for the decoder. The X5 answers `Busy` while
    /// another client holds it. Nothing opens a UCD2 stream, and its request ids start anywhere below the 30-bit limit.
    #[test]
    fn starts() {
        for (f, marker, kept) in [
            (Framing::X5, wire::MARK, &[][..]),
            (Framing::Ucd2(0), ucd2::HEAD, ucd2::HEAD),
        ] {
            for split in 0..marker.len() {
                let mut rx = vec![0xab; 100];
                rx.extend_from_slice(&marker[..split]);
                assert!(!f.start(&mut rx).unwrap());
                assert!(rx.len() < marker.len());
                rx.extend_from_slice(&marker[split..]);
                rx.push(42);
                assert!(f.start(&mut rx).unwrap());
                assert_eq!(rx, [kept, &[42]].concat());
            }
        }
        let mut rx = [b"xx", wire::BUSY].concat();
        assert!(matches!(Framing::X5.start(&mut rx), Err(Error::Busy)));
        let (x5, u) = (Framing::X5, Framing::Ucd2(0));
        assert_eq!((x5.first_id(), x5.hello()), (0, Some(wire::SYNC)));
        assert!(u.hello().is_none() && u.first_id() <= 0x3fff_ffff);
    }

    /// A request: the X5's fragments of at most `FRAG` bytes, only the last one the end; one UCD2 envelope, on the
    /// host counter that UCD2's heartbeats share and that skips 0.
    #[test]
    fn requests() {
        let mut sent = vec![];
        let mut keep = |p: &[u8]| {
            sent.push(p.to_vec());
            Ok(())
        };
        let mut f = Framing::X5;
        f.request(200, 9, &vec![7; wire::FRAG + 1], &mut vec![], &mut keep)
            .unwrap();
        let mut f = Framing::Ucd2(254);
        f.request(200, 9, &[1, 2], &mut vec![], &mut keep).unwrap();
        let hb = [f.heartbeat(), f.heartbeat()];
        let parts: Vec<(bool, usize)> = (sent[..2].iter())
            .map(|p| match Framing::X5.next(p).unwrap().unwrap().0 {
                Pkt::Msg {
                    code: 200,
                    id: 9,
                    end,
                    body,
                    ..
                } => (end, body.len()),
                _ => panic!("not the request"),
            })
            .collect();
        assert_eq!(parts, [(false, wire::FRAG), (true, 1)]);
        assert!(matches!(
            f.next(&sent[2]).unwrap().unwrap().0,
            Pkt::Msg {
                code: 200,
                id: 9,
                end: true,
                body: &[1, 2],
                ..
            }
        ));
        assert_eq!([sent[2][7], hb[0][7], hb[1][7]], [255, 1, 2]);
    }
}
