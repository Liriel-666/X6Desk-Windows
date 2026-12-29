//! Dedicated Media Foundation decoder worker. COM/MFT objects never cross threads.
use super::mf::{self, AdapterMftSession, MfOutputStatus};
use crate::pic::Codec;
use std::{collections::VecDeque, sync::mpsc::{self, Sender, SyncSender}, thread::{self, JoinHandle}};
/// Backend-neutral decoded frame returned by a Windows codec worker.
/// Timestamps use the shared 100-ns time base; pixel data is tightly packed NV12/P010.
#[derive(Debug)]
pub(crate) struct DecodedFrame {
    pub timestamp_100ns: i64,
    pub data: Vec<u8>,
}

/// Backend-neutral encoded access unit returned by a Windows codec worker.
#[derive(Debug)]
pub(crate) struct EncodedPacket {
    pub timestamp_100ns: i64,
    pub data: Vec<u8>,
}

pub(crate) trait DecoderBackend: Send {
    fn flush(&self) -> Result<(), String>;
    fn drain(&self) -> Result<Vec<DecodedFrame>, String>;
    fn submit(&self, data: Vec<u8>, timestamp: i64, duration: i64) -> Result<Vec<DecodedFrame>, String>;
}

pub(crate) trait EncoderBackend: Send {
    fn submit(&self, frame: Vec<u8>, timestamp: i64, duration: i64, force_keyframe: bool) -> Result<Vec<EncodedPacket>, String>;
    fn drain(&self) -> Result<Vec<EncodedPacket>, String>;
}

pub(crate) struct DecoderWorker { tx: Sender<Command>, thread: Option<JoinHandle<()>> }
enum Command { Submit { data: Vec<u8>, timestamp: i64, duration: i64, reply: SyncSender<Result<Vec<DecodedFrame>, String>> }, Flush { reply: SyncSender<Result<(), String>> }, Drain { reply: SyncSender<Result<Vec<DecodedFrame>, String>> }, Stop }
impl DecoderWorker {
    pub(crate) fn new(adapter: wgpu::AdapterInfo, codec: Codec, width: u32, height: u32, deep: bool) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel(); let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new().name("X6Desk Media Foundation decoder".into()).spawn(move || {
            let initialized = mf::activate_video_decoder_for_adapter(&adapter, codec, width, height, deep);
            let (session, mut output_info, output_subtype) = match initialized {
                Ok(value) => { if ready_tx.send(Ok(())).is_err() { return; } value }
                Err(error) => { let _ = ready_tx.send(Err(error)); return; }
            };
            worker_loop(session, &mut output_info, output_subtype, width, height, deep, rx);
        }).map_err(|e| format!("could not start Media Foundation decoder worker: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { tx, thread: Some(thread) }),
            Ok(Err(error)) => { let _ = thread.join(); Err(error) }
            Err(error) => { let _ = thread.join(); Err(format!("Media Foundation decoder worker exited during startup: {error}")) }
        }
    }
    pub(crate) fn flush(&self) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx.send(Command::Flush { reply: reply_tx }).map_err(|e| format!("Media Foundation decoder worker is unavailable: {e}"))?;
        reply_rx.recv().map_err(|e| format!("Media Foundation decoder worker dropped its flush response: {e}"))?
    }
    pub(crate) fn drain(&self) -> Result<Vec<DecodedFrame>, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx.send(Command::Drain { reply: reply_tx }).map_err(|e| format!("Media Foundation decoder worker is unavailable: {e}"))?;
        reply_rx.recv().map_err(|e| format!("Media Foundation decoder worker dropped its drain response: {e}"))?
    }
    pub(crate) fn submit(&self, data: Vec<u8>, timestamp: i64, duration: i64) -> Result<Vec<DecodedFrame>, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx.send(Command::Submit { data, timestamp, duration, reply: reply_tx }).map_err(|e| format!("Media Foundation decoder worker is unavailable: {e}"))?;
        reply_rx.recv().map_err(|e| format!("Media Foundation decoder worker dropped its response: {e}"))?
    }
}
impl Drop for DecoderWorker {
    fn drop(&mut self) { let _ = self.tx.send(Command::Stop); if let Some(thread) = self.thread.take() { let _ = thread.join(); } }
}
fn worker_loop(session: AdapterMftSession, output_info: &mut windows::Win32::Media::MediaFoundation::MFT_OUTPUT_STREAM_INFO,
    output_subtype: windows::core::GUID, width: u32, height: u32, deep: bool, rx: mpsc::Receiver<Command>) {
    let mut pending_timestamps = VecDeque::new();
    while let Ok(command) = rx.recv() {
        match command {
            Command::Submit { data, timestamp, duration, reply } => {
                let result = (|| {
                    session.submit_access_unit(0, &data, timestamp, duration)?;
                    pending_timestamps.push_back(timestamp);
                    let mut samples = Vec::new();
                    loop { match session.try_read_output(0, output_info.clone(), width, height, if deep { 2 } else { 1 })? {
                        MfOutputStatus::Sample(sample) => {
                            let output_timestamp = resolve_mf_output_timestamp(sample.timestamp_100ns, &mut pending_timestamps)
                                .ok_or_else(|| format!("Media Foundation output timestamp {} cannot be correlated unambiguously with pending inputs", sample.timestamp_100ns))?;
                            samples.push(DecodedFrame { timestamp_100ns: output_timestamp, data: sample.data });
                        },
                        MfOutputStatus::NeedMoreInput => break,
                        MfOutputStatus::StreamChange => *output_info = session.renegotiate_video_decoder_output(0, output_subtype, width, height)?,
                    }}
                    Ok(samples)
                })();
                // A failed ProcessOutput/drain attempt may leave the transform's
                // output state ambiguous. Do not let stale input timestamps be
                // assigned to frames produced by a later submission.
                let result = match result {
                    Ok(samples) => Ok(samples),
                    Err(error) => {
                        pending_timestamps.clear();
                        match session.flush_stream() {
                            Ok(()) => Err(error),
                            Err(flush_error) => Err(format!("{error}; decoder flush after output failure also failed: {flush_error}")),
                        }
                    }
                };
                let _ = reply.send(result);
            }
            Command::Flush { reply } => { pending_timestamps.clear(); let _ = reply.send(session.flush_stream()); }
            Command::Drain { reply } => {
                let result = (|| {
                    session.drain_stream()?;
                    let mut samples = Vec::new();
                    loop {
                        match session.try_read_output(0, output_info.clone(), width, height, if deep { 2 } else { 1 })? {
                            MfOutputStatus::Sample(sample) => {
                                let output_timestamp = resolve_mf_output_timestamp(sample.timestamp_100ns, &mut pending_timestamps)
                                    .ok_or_else(|| format!("Media Foundation drain output timestamp {} cannot be correlated unambiguously with pending inputs", sample.timestamp_100ns))?;
                                samples.push(DecodedFrame { timestamp_100ns: output_timestamp, data: sample.data });
                            },
                            MfOutputStatus::NeedMoreInput => break,
                            MfOutputStatus::StreamChange => *output_info = session.renegotiate_video_decoder_output(0, output_subtype, width, height)?,
                        }
                    }
                    Ok(samples)
                })();
                // Once drain fails, the transform may have consumed an
                // arbitrary subset of queued inputs. Do not carry those
                // timestamps into a later stream epoch.
                let result = match result {
                    Ok(samples) => Ok(samples),
                    Err(error) => {
                        pending_timestamps.clear();
                        match session.flush_stream() {
                            Ok(()) => Err(error),
                            Err(flush_error) => Err(format!("{error}; decoder flush after drain failure also failed: {flush_error}")),
                        }
                    }
                };
                let _ = reply.send(result);
            }
            Command::Stop => break,
        }
    }
    let _ = session.end_streaming();
}

/// Some Media Foundation decoder MFTs return output samples with timestamp 0
/// even though input samples were assigned unique timestamps. Preserve exact
/// matches when available; for the zero-timestamp case, recover the oldest
/// outstanding input token rather than dropping the decoded frame.
fn resolve_mf_output_timestamp(timestamp: i64, pending: &mut VecDeque<i64>) -> Option<i64> {
    if timestamp == 0 {
        // A FIFO fallback is only unambiguous when exactly one input is
        // outstanding. With multiple inputs, decoder reordering (B-frames)
        // makes guessing the corresponding presentation slot unsafe.
        return if pending.len() == 1 { pending.pop_front() } else { None };
    }
    if let Some(position) = pending.iter().position(|&candidate| candidate == timestamp) {
        return pending.remove(position);
    }
    None
}

/// Dedicated Media Foundation encoder worker. All COM/MFT interfaces are
/// created, used and dropped on this thread; only owned byte vectors cross it.
pub(crate) struct EncoderWorker {
    tx: Sender<EncoderCommand>,
    thread: Option<JoinHandle<()>>,
}
enum EncoderCommand {
    Submit { frame: Vec<u8>, timestamp: i64, duration: i64, force_keyframe: bool, reply: SyncSender<Result<Vec<EncodedPacket>, String>> },
    Drain { reply: SyncSender<Result<Vec<EncodedPacket>, String>> },
    Stop,
}
impl EncoderWorker {
    pub(crate) fn new(
        adapter: wgpu::AdapterInfo,
        codec: Codec,
        width: u32,
        height: u32,
        deep: bool,
        frame_rate: [u32; 2],
        bitrate: u32,
        gop: u32,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new().name("X6Desk Media Foundation encoder".into()).spawn(move || {
            let initialized = mf::activate_video_encoder_for_adapter(
                &adapter, codec, width, height, deep, frame_rate[0], frame_rate[1], bitrate, gop,
            );
            let (session, output_info) = match initialized {
                Ok(value) => { if ready_tx.send(Ok(())).is_err() { return; } value }
                Err(error) => { let _ = ready_tx.send(Err(error)); return; }
            };
            encoder_worker_loop(session, output_info, rx);
        }).map_err(|e| format!("could not start Media Foundation encoder worker: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { tx, thread: Some(thread) }),
            Ok(Err(error)) => { let _ = thread.join(); Err(error) }
            Err(error) => { let _ = thread.join(); Err(format!("Media Foundation encoder worker exited during startup: {error}")) }
        }
    }

    pub(crate) fn submit(&self, frame: Vec<u8>, timestamp: i64, duration: i64, force_keyframe: bool) -> Result<Vec<EncodedPacket>, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx.send(EncoderCommand::Submit { frame, timestamp, duration, force_keyframe, reply: reply_tx })
            .map_err(|e| format!("Media Foundation encoder worker is unavailable: {e}"))?;
        reply_rx.recv().map_err(|e| format!("Media Foundation encoder worker dropped its response: {e}"))?
    }

    pub(crate) fn drain(&self) -> Result<Vec<EncodedPacket>, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx.send(EncoderCommand::Drain { reply: reply_tx })
            .map_err(|e| format!("Media Foundation encoder worker is unavailable: {e}"))?;
        reply_rx.recv().map_err(|e| format!("Media Foundation encoder worker dropped its drain response: {e}"))?
    }
}
impl Drop for EncoderWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(EncoderCommand::Stop);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}
fn encoder_worker_loop(
    session: AdapterMftSession,
    output_info: windows::Win32::Media::MediaFoundation::MFT_OUTPUT_STREAM_INFO,
    rx: mpsc::Receiver<EncoderCommand>,
) {
    while let Ok(command) = rx.recv() {
        match command {
            EncoderCommand::Submit { frame, timestamp, duration, force_keyframe, reply } => {
                let result = (|| {
                    session.submit_video_frame(0, &frame, timestamp, duration, force_keyframe)?;
                    let mut samples = Vec::new();
                    while let Some(sample) = session.try_read_encoded_output(0, output_info.clone())? {
                        samples.push(EncodedPacket { timestamp_100ns: sample.timestamp_100ns, data: sample.data });
                    }
                    Ok(samples)
                })();
                let _ = reply.send(result);
            }
            EncoderCommand::Drain { reply } => {
                let result = (|| {
                    session.drain_stream()?;
                    let mut samples = Vec::new();
                    while let Some(sample) = session.try_read_encoded_output(0, output_info.clone())? {
                        samples.push(EncodedPacket { timestamp_100ns: sample.timestamp_100ns, data: sample.data });
                    }
                    Ok(samples)
                })();
                let _ = reply.send(result);
            }
            EncoderCommand::Stop => break,
        }
    }
    let _ = session.end_streaming();
}

impl DecoderBackend for DecoderWorker {
    fn flush(&self) -> Result<(), String> { DecoderWorker::flush(self) }
    fn drain(&self) -> Result<Vec<DecodedFrame>, String> { DecoderWorker::drain(self) }
    fn submit(&self, data: Vec<u8>, timestamp: i64, duration: i64) -> Result<Vec<DecodedFrame>, String> {
        DecoderWorker::submit(self, data, timestamp, duration)
    }
}

impl EncoderBackend for EncoderWorker {
    fn submit(&self, frame: Vec<u8>, timestamp: i64, duration: i64, force_keyframe: bool) -> Result<Vec<EncodedPacket>, String> {
        EncoderWorker::submit(self, frame, timestamp, duration, force_keyframe)
    }
    fn drain(&self) -> Result<Vec<EncodedPacket>, String> { EncoderWorker::drain(self) }
}
#[cfg(test)]
mod tests {
    use super::resolve_mf_output_timestamp;
    use std::collections::VecDeque;

    #[test]
    fn exact_output_timestamp_matches_its_input_even_when_reordered() {
        let mut pending = VecDeque::from([10_000_000, 20_000_000, 30_000_000]);

        assert_eq!(resolve_mf_output_timestamp(30_000_000, &mut pending), Some(30_000_000));
        assert_eq!(pending, VecDeque::from([10_000_000, 20_000_000]));
    }

    #[test]
    fn missing_zero_timestamp_uses_fallback_only_for_one_pending_input() {
        let mut single = VecDeque::from([10_000_000]);
        assert_eq!(resolve_mf_output_timestamp(0, &mut single), Some(10_000_000));
        assert!(single.is_empty());

        let mut ambiguous = VecDeque::from([10_000_000, 20_000_000]);
        assert_eq!(resolve_mf_output_timestamp(0, &mut ambiguous), None);
        assert_eq!(ambiguous, VecDeque::from([10_000_000, 20_000_000]));
    }

    #[test]
    fn zero_timestamp_with_no_pending_input_is_not_mapped_to_zero() {
        let mut pending = VecDeque::new();
        assert_eq!(resolve_mf_output_timestamp(0, &mut pending), None);
    }

    #[test]
    fn unknown_nonzero_timestamp_is_rejected_without_consuming_pending_inputs() {
        let mut pending = VecDeque::from([10_000_000, 20_000_000]);

        assert_eq!(resolve_mf_output_timestamp(99_000_000, &mut pending), None);
        assert_eq!(pending, VecDeque::from([10_000_000, 20_000_000]));
    }
}
