//! Read-only X6 control session. Do not expose the full X5 command set:
//! the camera worker would set the clock and start album and preview jobs.
use crate::{Camera, Error, Event, Result, pb, start, usb};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

pub struct Session {
    camera: Camera,
    events: Receiver<Event>,
    pub model: String,
    pub firmware: String,
}

impl Session {
    /// A validated settings response with the request ID proves the camera is
    /// listening. Old heartbeats can be queued when the USB interface reopens.
    pub fn open() -> Result<Self> {
        Self::identify(start(usb::Usb::open_x6, None))
    }

    fn identify(opening: crate::Opening) -> Result<Self> {
        let (camera, events) = opening.wait()?;
        let s = camera
            .settings(&[pb::Setting::Model, pb::Setting::Firmware])
            .wait()?;
        if s.model != "Insta360 X6" || s.firmware.trim().is_empty() {
            return Err(Error::Unexpected(format!(
                "not an X6 that answers: model {:?}, firmware {:?}",
                s.model, s.firmware
            )));
        }
        Ok(Self {
            camera,
            events,
            model: s.model,
            firmware: s.firmware,
        })
    }

    /// Battery, storage and capture status. A session that ended says why, whether it ended between reads or during
    /// this one: a read it fails only gets `Closed`.
    pub fn status(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        // the notifications since the last read are not needed
        let closed = |e| match e {
            Event::Closed(e) => Some(e),
            _ => None,
        };
        if let Some(e) = self.events.try_iter().find_map(closed) {
            return Err(e);
        }
        self.read().map_err(|e| match e {
            Error::Closed => self.cause(),
            e => e,
        })
    }

    fn read(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        let s = self
            .camera
            .settings(&[pb::Setting::Battery, pb::Setting::Storage])
            .wait()?;
        // The legacy helper defaults an absent status to idle. Require presence here.
        let capture = self
            .camera
            .send(crate::code::CAPTURE_STATUS, vec![], crate::T, |b| {
                crate::dec::<pb::CaptureStatusReply>(b)?
                    .status
                    .ok_or_else(|| Error::Unexpected("no capture status".into()))
            })
            .wait()?;
        Ok((s, capture))
    }

    /// Why the session ended: its closing event, which the I/O thread sends right after failing the pending requests
    /// (then it drops the channel), else `Closed`.
    fn cause(&self) -> Error {
        let end = Instant::now() + Duration::from_secs(1);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.events.recv_timeout(left) {
                Ok(Event::Closed(e)) => return e,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Error::Closed
    }

    pub fn close(self) -> Result<()> {
        self.camera.close().wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Link, Msg, code, framing::Framing, ucd2, wire};
    use prost::Message;
    use std::sync::mpsc::Sender;

    #[derive(Clone, Copy)]
    enum Scenario {
        Normal,
        WrongModel,
        Unplug,
        BadCrc,
        MissingStatus,
        /// A corrupt packet after the first whole status read.
        BadCrcLater,
    }

    struct Device {
        tx: Sender<Msg>,
        scenario: Scenario,
        sent: usize,
    }

    impl Link for Device {
        fn framing(&self) -> Framing {
            Framing::Ucd2(0)
        }
        fn send(&mut self, b: &[u8]) -> std::io::Result<()> {
            // Count independently of the sender, including interleaved heartbeats.
            assert_eq!(usize::from(b[7]), self.sent % 255 + 1);
            self.sent += 1;
            let mut then = None;
            let response = match ucd2::decode(b).unwrap() {
                ucd2::Packet::Heartbeat(_) => {
                    // A stale fragment followed by a split heartbeat.
                    if self.sent == 1 {
                        self.tx.send(Msg::Rx(vec![0xaa, 0xbb])).unwrap();
                    }
                    ucd2::encode(5, 0, &[])
                }
                ucd2::Packet::Message {
                    code: method,
                    id,
                    body,
                    end: true,
                    notification: false,
                    ..
                } => {
                    let mut p = wire::message_header(200, id, true).to_vec();
                    match method {
                        code::READ_SETTINGS => {
                            let keys = pb::ReadSettings::decode(body).unwrap().keys;
                            let mut settings = pb::Settings::default();
                            if keys == [pb::Setting::Model as i32, pb::Setting::Firmware as i32] {
                                // A delayed reply from a previous session must not satisfy this read.
                                let stale = wire::message_header(200, id ^ 1, true);
                                self.tx.send(Msg::Rx(ucd2::encode(4, 7, &stale))).unwrap();
                                settings.model = match self.scenario {
                                    Scenario::WrongModel => "unknown",
                                    _ => "Insta360 X6",
                                }
                                .into();
                                settings.firmware = "test".into();
                            } else {
                                assert_eq!(
                                    keys,
                                    [pb::Setting::Battery as i32, pb::Setting::Storage as i32]
                                );
                                match self.scenario {
                                    Scenario::Unplug => {
                                        self.tx.send(Msg::Gone(Error::NoDevice)).unwrap();
                                        return Ok(());
                                    }
                                    Scenario::BadCrc => {
                                        let mut frame = ucd2::encode(4, 1, &p);
                                        frame[7] ^= 1;
                                        self.tx.send(Msg::Rx(frame)).unwrap();
                                        return Ok(());
                                    }
                                    _ => settings.battery = Some(Default::default()),
                                }
                            }
                            pb::ReadSettingsReply {
                                settings: Some(settings),
                                ..Default::default()
                            }
                            .encode(&mut p)
                            .unwrap();
                        }
                        code::CAPTURE_STATUS => {
                            assert!(body.is_empty());
                            if !matches!(self.scenario, Scenario::MissingStatus) {
                                pb::CaptureStatusReply {
                                    status: Some(Default::default()),
                                }
                                .encode(&mut p)
                                .unwrap();
                            }
                            if matches!(self.scenario, Scenario::BadCrcLater) {
                                let mut frame =
                                    ucd2::encode(4, 2, &wire::message_header(200, 0, true));
                                frame[7] ^= 1;
                                then = Some(frame);
                            }
                        }
                        _ => panic!("unexpected command {method}"),
                    }
                    ucd2::encode(4, 0, &p)
                }
                _ => panic!("unexpected packet"),
            };
            for part in response.chunks(5) {
                self.tx.send(Msg::Rx(part.to_vec())).unwrap();
            }
            if let Some(frame) = then {
                self.tx.send(Msg::Rx(frame)).unwrap();
            }
            Ok(())
        }
        fn http_open(&mut self, _: u32, _: &[u8]) -> std::io::Result<()> {
            unreachable!()
        }
        fn http_ack(&mut self, _: u32, _: u64) -> std::io::Result<()> {
            unreachable!()
        }
        fn http_close(&mut self, _: u32) -> std::io::Result<()> {
            unreachable!()
        }
        fn busy(&self) -> bool {
            false
        }
        fn host(&self) -> &str {
            ""
        }
        fn stop(&mut self) {}
    }

    fn open(scenario: Scenario) -> Result<Session> {
        Session::identify(start(
            move |tx, _| {
                Ok(Device {
                    tx,
                    scenario,
                    sent: 0,
                })
            },
            None,
        ))
    }

    #[test]
    fn read_only_session() {
        let wrong = open(Scenario::WrongModel);
        assert!(
            matches!(&wrong, Err(Error::Unexpected(s)) if s.contains("\"unknown\"")),
            "{:?}",
            wrong.err()
        );
        let session = open(Scenario::Normal).unwrap();
        assert_eq!(session.firmware, "test");
        // Two requests per status read cross the 255 -> 1 boundary twice.
        for _ in 0..260 {
            assert!(session.status().unwrap().0.battery.is_some());
        }
        session.close().unwrap();
    }

    #[test]
    fn missing_is_not_idle() {
        let s = open(Scenario::MissingStatus).unwrap();
        assert!(matches!(s.status(), Err(Error::Unexpected(_))));
        s.close().unwrap();
    }

    /// A read the session's end fails returns why it ended, as does the next read once it ended between reads.
    #[test]
    fn interrupted_status() {
        for scenario in [Scenario::Unplug, Scenario::BadCrc, Scenario::BadCrcLater] {
            let session = open(scenario).unwrap();
            if matches!(scenario, Scenario::BadCrcLater) {
                session.status().unwrap();
            }
            let r = session.status();
            assert!(
                matches!(
                    (scenario, &r),
                    (Scenario::Unplug, Err(Error::NoDevice))
                        | (Scenario::BadCrc | Scenario::BadCrcLater, Err(Error::Desync))
                ),
                "{:?}",
                r.err()
            );
        }
    }

    #[test]
    #[ignore = "requires an X6 in USB Android App mode"]
    fn real_x6() {
        use std::time::{Duration, Instant};
        eprintln!("Waiting up to 90 seconds for an X6. Select Control with Android now.");
        let deadline = Instant::now() + Duration::from_secs(90);
        let session = loop {
            match Session::open() {
                Err(Error::NoDevice) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                result => break result.unwrap(),
            }
        };
        eprintln!("{} {}", session.model, session.firmware);
        assert!(!session.firmware.is_empty());
        for _ in 0..2 {
            let (s, capture) = session.status().unwrap();
            eprintln!(
                "battery {:?}, storage {:?}, capture {:?}",
                s.battery, s.storage, capture
            );
            assert!(s.battery.is_some());
            std::thread::sleep(Duration::from_millis(1200));
        }
        session.close().unwrap();
    }
}
