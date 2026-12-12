//! Media Foundation process runtime.
//!
//! The runtime is shared by the Windows decoder and encoder. This module only
//! owns MF startup/shutdown; transform selection, sample negotiation and the
//! D3D11/D3D12 surface bridge live in the codec backend and must not be inferred
//! from successful startup.
use std::sync::{Arc, OnceLock};
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL};

struct Runtime;

impl Runtime {
    fn start() -> windows::core::Result<Self> {
        // MF_VERSION is 0x20070 (Windows 7 / MF 2.7 ABI); current Windows 10/11
        // implementations accept this baseline version.
        unsafe { MFStartup(0x0002_0070, MFSTARTUP_FULL)? };
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // MFShutdown is process-global and must run after every session is gone.
        let _ = unsafe { MFShutdown() };
    }
}

/// A process-wide MF runtime lease. Clone it into every decoder/encoder session.
#[derive(Clone)]
pub(crate) struct MediaFoundation(Arc<Runtime>);

impl MediaFoundation {
    pub(crate) fn acquire() -> windows::core::Result<Self> {
        static RUNTIME: OnceLock<Arc<Runtime>> = OnceLock::new();
        if let Some(runtime) = RUNTIME.get() {
            return Ok(Self(runtime.clone()));
        }
        let runtime = Arc::new(Runtime::start()?);
        let _ = RUNTIME.set(runtime.clone());
        Ok(Self(RUNTIME.get().cloned().unwrap_or(runtime)))
    }

    /// Keep the process runtime lease live for the lifetime of a codec session.
    pub(crate) fn keep_alive(&self) {
        let _ = Arc::strong_count(&self.0);
    }
}
