//! Outside Linux: the DMA-BUF export and the PipeWire camera node have nothing to talk to (they are Linux kernel and
//! desktop interfaces), so these stand-ins keep the API the app builds against and refuse to start: `pw::Cam::new` and
//! `dmabuf::Image::new` fail with [`unsupported`], and the app shows that.
use std::io;

/// Why an output does not start here.
pub fn unsupported() -> io::Error {
    let why = "only on Linux (DMA-BUF, PipeWire)";
    io::Error::new(io::ErrorKind::Unsupported, why)
}

pub mod dmabuf {
    #[cfg(unix)]
    use std::os::fd::OwnedFd;
    #[cfg(windows)]
    type OwnedFd = std::fs::File;
    use video::{Error, Gpu, Result};

    pub const LINEAR: u64 = 0;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum Fmt {
        /// R, G, B, A bytes: DRM ABGR8888, PipeWire RGBx / RGBA
        Rgba,
        /// B, G, R, A bytes: DRM ARGB8888, PipeWire BGRx / BGRA
        Bgra,
        /// render through the plane views `R8Unorm` / `Rg8Unorm`
        Nv12,
    }

    impl Fmt {
        pub fn wgpu(self) -> wgpu::TextureFormat {
            match self {
                Fmt::Rgba => wgpu::TextureFormat::Rgba8Unorm,
                Fmt::Bgra => wgpu::TextureFormat::Bgra8Unorm,
                Fmt::Nv12 => wgpu::TextureFormat::NV12,
            }
        }

        /// DRM fourcc
        pub fn drm(self) -> u32 {
            u32::from_le_bytes(*match self {
                Fmt::Rgba => b"AB24",
                Fmt::Bgra => b"AR24",
                Fmt::Nv12 => b"NV12",
            })
        }
    }

    /// A memory plane in the DMA-BUF: byte offset, row pitch and size.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Plane {
        pub off: u32,
        pub stride: u32,
        pub len: u32,
    }

    /// None here.
    pub fn modifiers(_: &Gpu, _: Fmt, _: wgpu::TextureUsages, _: u32, _: u32) -> Vec<(u64, u32)> {
        vec![]
    }

    pub struct Image {
        pub tex: wgpu::Texture,
        pub fmt: Fmt,
        pub w: u32,
        pub h: u32,
        pub modifier: u64,
        // a DMA-BUF: Unix only (Windows has none to name)
        #[cfg(unix)]
        pub fd: OwnedFd,
        pub planes: Vec<Plane>,
        pub size: u64,
    }

    fn no() -> Error {
        Error::Gpu(super::unsupported().to_string())
    }

    impl Image {
        pub fn new(
            _: &Gpu,
            _: Fmt,
            _: u32,
            _: u32,
            _: wgpu::TextureUsages,
            _: &[u64],
        ) -> Result<Image> {
            Err(no())
        }

        pub fn acquire(&self) -> Result<()> {
            Err(no())
        }

        #[cfg(unix)]
        pub fn release(&self) -> Result<OwnedFd> {
            Err(no())
        }
    }

    pub struct Ring {
        pub imgs: Vec<Image>,
    }

    impl Ring {
        pub fn new(
            _: &Gpu,
            _: Fmt,
            _: u32,
            _: u32,
            _: wgpu::TextureUsages,
            _: &[u64],
            _: usize,
        ) -> Result<Ring> {
            Err(no())
        }

        pub fn next(&mut self, _: impl Fn(usize) -> bool) -> Option<usize> {
            None
        }
    }
}

pub mod pw {
    use super::dmabuf::{Fmt, Image};
    use std::{io, sync::Arc};
    use video::Gpu;

    pub const USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
        .union(wgpu::TextureUsages::TEXTURE_BINDING)
        .union(wgpu::TextureUsages::COPY_SRC)
        .union(wgpu::TextureUsages::COPY_DST)
        .union(wgpu::TextureUsages::STORAGE_BINDING);
    /// Flat 1080p and the 2:1 equirect.
    pub const SIZES: [[u32; 2]; 2] = [[1920, 1080], [3840, 1920]];

    /// The negotiated stream.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Mode {
        pub fmt: Fmt,
        pub w: u32,
        pub h: u32,
        pub modifier: Option<u64>,
    }

    /// Never published here.
    pub enum Cam {}

    impl Cam {
        pub fn new(_: Arc<Gpu>, _: &str, _: &[[u32; 2]], _: u32) -> io::Result<Cam> {
            Err(super::unsupported())
        }

        pub fn node(&self) -> Option<u32> {
            match *self {}
        }

        pub fn mode(&self) -> Option<Mode> {
            match *self {}
        }

        pub fn error(&self) -> Option<String> {
            match *self {}
        }

        pub fn dequeue(&self) -> video::Result<Option<Frame<'_>>> {
            match *self {}
        }
    }

    pub struct Frame<'a> {
        pub img: Arc<Image>,
        pub mode: Mode,
        cam: &'a Cam,
    }

    impl Frame<'_> {
        pub fn queue(self, _: u64) -> video::Result<()> {
            match *self.cam {}
        }
    }
}
