//! Backend-neutral Windows FFmpeg codec interfaces.
#[derive(Debug)]
pub(crate) struct DecodedFrame {
    pub timestamp_100ns: i64,
    pub data: Vec<u8>,
}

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
