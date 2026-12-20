//! Explicit read-only USB diagnostics, independent of the GPU and legacy worker.
use link::{Error, x6::Session};
use serde_json::{Value, json};
use std::{ffi::OsString, time::Duration};

fn sample(s: &Session) -> link::Result<Value> {
    let (settings, capture) = s.status()?;
    Ok(json!({
        "model": s.model, "firmware": s.firmware,
        "battery": settings.battery.map(|b| json!({"level":b.level,"scale":b.scale,"power":b.power})),
        "storage": settings.storage.map(|v| json!({"card":v.card,"free":v.free,"total":v.total})),
        "capture": {"state":capture.state,"elapsed":capture.elapsed}
    }))
}

// Drop a failed session before discovery. Never reuse a previous reading.
fn poll<S>(
    session: &mut Option<S>,
    open: impl FnOnce() -> link::Result<S>,
    read: impl FnOnce(&S) -> link::Result<Value>,
) -> link::Result<Value> {
    if session.is_none() {
        *session = Some(open()?);
    }
    let result = read(session.as_ref().unwrap());
    if result.is_err() {
        *session = None;
    }
    result
}

/// What watch mode reconnects after: the camera gone, silent or out of step. Another model or an answer without what
/// the read needs ends it.
fn transient(e: &Error) -> bool {
    matches!(
        e,
        Error::Closed
            | Error::NoDevice
            | Error::Timeout
            | Error::Silent(_)
            | Error::Io(_)
            | Error::Desync
    )
}

pub fn run(args: &[OsString]) -> i32 {
    let watch = match args {
        [] => false,
        [a] if a == "--watch" => true,
        _ => {
            eprintln!("Usage: x5desk --x6-status [--watch]");
            return 2;
        }
    };
    let mut session = None;
    let mut last_error = None;
    loop {
        match poll(&mut session, Session::open, sample) {
            Ok(value) => {
                println!("{value}");
                last_error = None;
                if !watch {
                    return match session.take().unwrap().close() {
                        Ok(()) => 0,
                        Err(e) => {
                            eprintln!("X6 close: {e}");
                            1
                        }
                    };
                }
            }
            Err(e) => {
                let message = e.to_string();
                if last_error.as_ref() != Some(&message) {
                    eprintln!("X6: {message}");
                }
                if !watch || !transient(&e) {
                    return 1;
                }
                last_error = Some(message);
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_without_stale_status() {
        let mut session = None;
        assert!(
            poll(
                &mut session,
                || Err(Error::NoDevice),
                |_: &u8| unreachable!()
            )
            .is_err()
        );
        assert_eq!(poll(&mut session, || Ok(1), |n| Ok(json!(n))).unwrap(), 1);
        assert!(poll(&mut session, || unreachable!(), |_| Err(Error::Closed)).is_err());
        assert!(session.is_none());
        assert_eq!(poll(&mut session, || Ok(2), |n| Ok(json!(n))).unwrap(), 2);
    }

    #[test]
    fn desync_is_transient() {
        assert!(transient(&Error::Desync) && transient(&Error::Closed));
        assert!(!transient(&Error::Unexpected("no capture status".into())));
    }
}
