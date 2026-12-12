//! Media Foundation process runtime.
//!
//! The runtime is shared by Windows codec sessions. This module owns only MF
//! startup/shutdown; decoder transforms, sample negotiation and the D3D12
//! surface bridge are implemented by the codec backend.
use std::sync::{Arc, OnceLock};

const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_FULL: u32 = 0;

/// Media Foundation's process-global startup API lives in mfplat.dll.
#[link(name = "mfplat")]
unsafe extern "system" {
    fn MFStartup(version: u32, flags: u32) -> i32;
    fn MFShutdown() -> i32;
}

struct Runtime;

impl Runtime {
    fn start() -> Result<Self, String> {
        // MF_VERSION 2.7 is the baseline ABI supported by Windows 10/11.
        let hr = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) };
        if hr < 0 {
            return Err(format!("MFStartup failed: HRESULT 0x{:08X}", hr as u32));
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

/// A process-wide MF runtime lease, cloned by decoder and encoder sessions.
#[derive(Clone)]
pub(crate) struct MediaFoundation(Arc<Runtime>);

impl MediaFoundation {
    pub(crate) fn acquire() -> Result<Self, String> {
        static RUNTIME: OnceLock<Result<Arc<Runtime>, String>> = OnceLock::new();
        match RUNTIME.get_or_init(|| Runtime::start().map(Arc::new)) {
            Ok(runtime) => Ok(Self(runtime.clone())),
            Err(error) => Err(error.clone()),
        }
    }

    /// Keep the process runtime lease live for the lifetime of a codec session.
    pub(crate) fn keep_alive(&self) {
        let _ = Arc::strong_count(&self.0);
    }
}
