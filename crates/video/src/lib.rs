//! The shared device (`Gpu`), H.265 / H.264 parsers, hardware decode into NV12 / P010 pictures that wgpu samples and
//! encode from NV12 / P010 pictures that wgpu fills: Vulkan Video on Linux, VideoToolbox on macOS (`mac`), with the
//! same API. A decoded frame's planes come from `Ring::planes` on both.
mod bits;
// the Vulkan encoder writes its parameter sets; `check` and the parser tests write test streams
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
mod bitw;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod check;
#[cfg(target_os = "linux")]
pub mod decode;
#[cfg(target_os = "linux")]
pub mod encode;
#[cfg(target_os = "linux")]
pub mod gpu;
pub mod h264;
pub mod h265;
#[cfg(target_os = "macos")]
mod mac;
mod pic;
mod stream;

#[cfg(target_os = "windows")]
pub mod windows;

/// Windows D3D12 adapter discovery and device creation. Media Foundation codec interop is not yet implemented.
#[cfg(target_os = "windows")]
pub use windows::gpu as gpu;
#[cfg(target_os = "windows")]
pub use windows::gpu as windows_gpu;

#[cfg(target_os = "macos")]
pub use mac::{decode, encode, gpu};
#[cfg(target_os = "windows")]
pub use windows::{decode, encode};

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use decode::{Decoder, Ring};
#[cfg(target_os = "windows")]
pub use windows::decode::{Decoder, Ring};
pub use pic::Codec;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use encode::{Encoder, Input};
#[cfg(target_os = "windows")]
pub use windows::encode::{Encoder, Input};
pub use stream::{Cfg, Packet, Rate};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use gpu::Gpu;
#[cfg(target_os = "linux")]
pub use gpu::VideoQueue;
#[cfg(target_os = "windows")]
pub use windows::gpu::Gpu;

/// Windows D3D12 adapters and machine-wide Media Foundation hardware-transform presence.
#[cfg(target_os = "windows")]
pub fn list(i: &wgpu::Instance) -> Vec<(wgpu::AdapterInfo, [String; 2], bool)> {
    let adapters = pollster::block_on(i.enumerate_adapters(wgpu::Backends::DX12));
    let default = adapters.iter().max_by_key(|a| match a.get_info().device_type {
        wgpu::DeviceType::DiscreteGpu => 4,
        wgpu::DeviceType::IntegratedGpu => 3,
        wgpu::DeviceType::Other => 2,
        wgpu::DeviceType::VirtualGpu => 1,
        wgpu::DeviceType::Cpu => 0,
    }).map(|a| a.get_info());
    // MFT registrations are machine-wide, not per D3D12 adapter; do not imply
    // that a transform is bound to the card shown on any particular row.
    let support = windows::mf::hardware_codecs().unwrap_or_default();
    let decode = [
        (support.h265_decode, "H.265"),
        (support.h265_main10_decode, "H.265 Main10"),
        (support.h264_decode, "H.264"),
    ].into_iter().filter_map(|(yes, name)| yes.then_some(name)).collect::<Vec<_>>();
    let encode = [
        (support.h265_encode, "H.265"),
        (support.h265_main10_encode, "H.265 Main10"),
        (support.h264_encode, "H.264"),
    ].into_iter().filter_map(|(yes, name)| yes.then_some(name)).collect::<Vec<_>>();
    let dec = if decode.is_empty() { "no hardware decoder enumerated".into() } else { format!("{} (system-wide MF)", decode.join(", ")) };
    let enc = if encode.is_empty() { "no hardware encoder enumerated".into() } else { format!("{} (system-wide MF)", encode.join(", ")) };
    adapters.iter().map(|a| {
        let info = a.get_info();
        (info.clone(), [dec.clone(), enc.clone()], default.as_ref() == Some(&info))
    }).collect()
}

#[cfg(target_os = "windows")]
pub fn infos() -> Vec<(wgpu::AdapterInfo, bool)> {
    let mut d = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    d.backends = wgpu::Backends::DX12;
    list(&wgpu::Instance::new(d)).into_iter().map(|(i, _, default)| (i, default)).collect()
}

#[cfg(target_os = "windows")]
pub fn names() -> Vec<String> {
    infos().into_iter().map(|(i, _)| i.name).collect()
}

#[cfg(target_os = "windows")]
pub fn gpus() -> String {
    let mut out = String::from("GPUs, for --gpu <index or a part of the name>:");
    for (n, (info, codecs, default)) in {
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        d.backends = wgpu::Backends::DX12;
        list(&wgpu::Instance::new(d)).into_iter().enumerate()
    } {
        out += &format!("\n  {n}: {} (driver {} {}); decodes {}; encodes {}{}", info.name, info.driver, info.driver_info, codecs[0], codecs[1], if default { " (the default)" } else { "" });
    }
    out
}

/// The adapter `--gpu` chose for every `Gpu` of the process: an index in [`gpus`]' list or a part of an adapter's
/// name ([`pick`]); unset, wgpu's high-performance adapter, as without the flag.
pub static PICK: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// [`PICK`] is a preference (the Settings screen's), not `--gpu`'s choice: when its device doesn't open, `Gpu::first`
/// goes on with the others as without it.
pub static PREFER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The test hook's (`X5DESK_TEST=gpu-open-fail`): the device of the first adapter `Gpu::first` tries does not open.
pub static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Which of the adapters named `n` `w` means: index `w`, else the one whose name has `w` in it, in any case.
pub fn pick(n: &[String], w: &str) -> std::result::Result<usize, String> {
    let l = w.to_lowercase();
    let m: Vec<usize> = match w.parse() {
        Ok(i) if i < n.len() => vec![i],
        _ => (0..n.len())
            .filter(|&i| n[i].to_lowercase().contains(&l))
            .collect(),
    };
    match m[..] {
        [i] => Ok(i),
        [] => Err(format!("no GPU is {w:?} or has it in its name")),
        _ => Err(format!(
            "{w:?} is in {} GPUs' names: give the index",
            m.len()
        )),
    }
}

/// wgpu's high-performance adapter: the one taken without `--gpu`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn best(i: &wgpu::Instance) -> Result<wgpu::Adapter> {
    pollster::block_on(i.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| Error::Gpu(e.to_string()))
}

/// The adapter of `Gpu::new`: [`PICK`]'s, else [`best`]. Err: none, or `PICK` names none or several (with the list).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn adapter(i: &wgpu::Instance) -> Result<wgpu::Adapter> {
    let Some(w) = PICK.get() else { return best(i) };
    let mut a = pollster::block_on(i.enumerate_adapters(wgpu::Backends::all()));
    let n: Vec<_> = a.iter().map(|a| a.get_info().name).collect();
    let k = pick(&n, w).map_err(|e| Error::Gpu(format!("--gpu: {e}\n{}", table(&list(i)))))?;
    Ok(a.swap_remove(k))
}

/// The adapters of `Gpu::first`, in the order it tries them: [`adapter`]'s, then, unless `--gpu` chose it (the user
/// asked for that card: none in its place; a [`PREFER`]red one has them), the others as wgpu ranks them ([`rank`]).
/// Err: [`adapter`]'s.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn adapters(i: &wgpu::Instance) -> Result<Vec<wgpu::Adapter>> {
    let d = adapter(i)?;
    if PICK.get().is_some() && !PREFER.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(vec![d]);
    }
    let d = d.get_info();
    let mut a = pollster::block_on(i.enumerate_adapters(wgpu::Backends::all()));
    a.sort_by_key(|a| place(&a.get_info(), &d));
    Ok(a)
}

/// Where adapter `x` comes in `Gpu::first`'s order: [`adapter`]'s (`d`) first, then by [`rank`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn place(x: &wgpu::AdapterInfo, d: &wgpu::AdapterInfo) -> (bool, u8) {
    (x != d, rank(x.device_type))
}

/// wgpu's rank of an adapter type for high performance, best first (wgpu-core's `request_adapter` takes the first
/// adapter of the best rank there is).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rank(t: wgpu::DeviceType) -> u8 {
    use wgpu::DeviceType as D;
    match t {
        D::DiscreteGpu => 0,
        D::IntegratedGpu => 1,
        D::Other => 2,
        D::VirtualGpu => 3,
        D::Cpu => 4,
    }
}

/// `f` on each of `c` in turn until one passes: its answer, and why each one before it failed (`<name>: <error>`, `n`
/// naming one; `; ` between). Err: the only one's error as it is, every one's when several failed.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn fall<C, T, E: From<Error> + std::fmt::Display>(
    c: impl IntoIterator<Item = C>,
    n: impl Fn(&C) -> String,
    mut f: impl FnMut(C) -> std::result::Result<T, E>,
) -> std::result::Result<(T, Option<String>), E> {
    let list = |no: &[(String, E)]| {
        let v: Vec<_> = no.iter().map(|(n, e)| format!("{n}: {e}")).collect();
        v.join("; ")
    };
    let mut no = vec![];
    for c in c {
        let w = n(&c);
        match f(c) {
            Ok(t) => return Ok((t, (!no.is_empty()).then(|| list(&no)))),
            Err(e) => no.push((w, e)),
        }
    }
    match no.len() {
        0 => Err(Error::Gpu("no GPU to try".into()).into()),
        1 => Err(no.remove(0).1),
        _ => Err(Error::Gpu(list(&no)).into()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Gpu {
    /// `Gpu::new`'s adapter, else the next one that comes up: the first of [`adapters`] that `take` accepts whose
    /// device opens and passes `ok` (both given the adapter's place there: 0 is `Gpu::new`'s), with `ok`'s answer;
    /// `passed_over` says why each one before it failed. `take` is asked of each in turn just before it would be
    /// tried, so what it says of one comes before that one's device opens. Err: the only one tried's error as it is,
    /// else every one's.
    pub fn first<T, E: From<Error> + std::fmt::Display>(
        take: impl Fn(usize, &wgpu::AdapterInfo) -> bool,
        mut ok: impl FnMut(usize, &Gpu) -> std::result::Result<T, E>,
    ) -> std::result::Result<(Gpu, T), E> {
        let i = gpu::instance();
        let c = (adapters(&i)?.into_iter().enumerate()).filter(|(k, a)| take(*k, &a.get_info()));
        let ((mut g, t), w) = fall(
            c,
            |a| a.1.get_info().name,
            |(k, a)| {
                if k == 0 && FAIL.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(Error::Gpu(
                        "its device did not open (X5DESK_TEST=gpu-open-fail)".into(),
                    )
                    .into());
                }
                let g = Gpu::on(i.clone(), a)?;
                ok(k, &g).map(|t| (g, t))
            },
        )?;
        g.passed_over = w;
        Ok((g, t))
    }
}

/// Every adapter of `i` in `--gpu list`'s order (its indices): its info, the H.265 and H.264 it decodes and encodes,
/// whether it is the default (wgpu's high-performance adapter, the one taken without `--gpu`). Opens no device.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn list(i: &wgpu::Instance) -> Vec<(wgpu::AdapterInfo, [String; 2], bool)> {
    let def = best(i).ok().map(|d| d.get_info());
    let a = pollster::block_on(i.enumerate_adapters(wgpu::Backends::all()));
    (a.iter())
        .map(|a| {
            let x = a.get_info();
            let d = def.as_ref() == Some(&x);
            (x, gpu::codecs(a), d)
        })
        .collect()
}

/// [`list`]'s adapters: each one's info and whether it is the default; opens no device.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn infos() -> Vec<(wgpu::AdapterInfo, bool)> {
    (list(&gpu::instance()).into_iter())
        .map(|(x, _, d)| (x, d))
        .collect()
}

/// The adapters' names in `--gpu list`'s order (its indices); opens no device.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn names() -> Vec<String> {
    let i = gpu::instance();
    let a = pollster::block_on(i.enumerate_adapters(wgpu::Backends::all()));
    a.iter().map(|a| a.get_info().name).collect()
}

/// [`list`]'s adapters as `--gpu list` shows them: index, name, driver, the H.265 and H.264 it decodes and encodes,
/// the default marked.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn table(a: &[(wgpu::AdapterInfo, [String; 2], bool)]) -> String {
    let mut s = String::from("GPUs, for --gpu <index or a part of the name>:");
    for (k, (x, [d, e], def)) in a.iter().enumerate() {
        let v = format!("{} {}", x.driver, x.driver_info);
        let drv = match v.trim() {
            "" => String::new(),
            v => format!(", driver {v}"),
        };
        let m = if *def { " (the default)" } else { "" };
        s += &format!("\n  {k}: {}{drv}; decodes {d}; encodes {e}{m}", x.name);
    }
    if a.is_empty() {
        s += "\n  none found";
    }
    s
}

/// `x5desk --gpu list`: every adapter, as [`table`] shows them.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn gpus() -> String {
    table(&list(&gpu::instance()))
}

#[derive(Debug)]
pub enum Error {
    Vk(ash::vk::Result),
    /// Malformed or unsupported stream, or a missing parameter set / reference.
    Bad(&'static str),
    /// Device setup failed.
    Gpu(String),
    /// A macOS framework call failed with this OSStatus / CVReturn.
    Os(&'static str, i32),
    /// `Decoder::decode`: the output slot is still held by its consumer; nothing was decoded, retry.
    /// `Input::acquire`: the encoder has not finished the slot's last frame; `Encoder::encode`: `encode::SLOTS`
    /// frames are in flight, collect a packet first.
    Full,
    /// `Decoder::decode`: an H.265 RASL picture of a BLA or of a CRA where decoding started or restarted
    /// (`Decoder::restart`), or a picture shown before the H.264 non-IDR I picture there: it may reference pictures
    /// before that point, so it is neither decoded nor output, and no frame index is used. Nothing changed but the
    /// parameter sets it carried and, H.264, its reference marking (as a non-existing frame) and POC / frame_num state.
    Skip,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<ash::vk::Result> for Error {
    fn from(r: ash::vk::Result) -> Self {
        Error::Vk(r)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Vk(r) => write!(f, "Vulkan: {r}"),
            Error::Bad(s) => write!(f, "stream: {s}"),
            Error::Gpu(s) => write!(f, "GPU setup: {s}"),
            Error::Os(c, s) => write!(f, "{c}: OSStatus {s}"),
            Error::Full => write!(f, "output ring full"),
            Error::Skip => write!(f, "leading picture skipped"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    /// `--gpu`'s value: an adapter's index, else a part of one adapter's name in any case (an index past the last one
    /// too); one in no name or in several is an error.
    #[test]
    fn pick() {
        let n = [
            "NVIDIA GeForce RTX 4090",
            "AMD Radeon 8060S Graphics (RADV GFX1151)",
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
        ]
        .map(String::from);
        let p = |w| super::pick(&n, w);
        assert_eq!(
            [
                p("0"),
                p("2"),
                p("4090"),
                p("rtx"),
                p("8060S"),
                p("xtx"),
                p("31")
            ],
            [Ok(0), Ok(2), Ok(0), Ok(0), Ok(1), Ok(2), Ok(2)]
        );
        assert!(p("radeon").unwrap_err().contains("in 2 GPUs' names"));
        assert!(p("intel").unwrap_err().contains("no GPU"));
        assert!(p("12").unwrap_err().contains("no GPU"));
    }

    /// The fallback over adapters 0, 1, 2 (`Gpu::first`'s order): the default failing, the next is taken and the
    /// default's error kept; the default passing, nothing is passed over. One adapter tried (the only one, or the one
    /// `--gpu` chose: `adapters` hands over that one alone) fails with its own error, as without the fallback; several
    /// failing, with every one's; none, with that. After the default, wgpu's rank: discrete, integrated, other,
    /// virtual, CPU.
    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fall() {
        use super::Error;
        let names = ["RTX 4090", "Radeon 8060S", "Arc B580"];
        let n = |k: &usize| names[*k].to_string();
        let f = |bad: &'static [usize]| {
            move |k: usize| match bad.contains(&k) {
                true => Err(Error::Bad("broken")),
                false => Ok(k),
            }
        };
        let fall = |c: std::ops::Range<usize>, bad: &'static [usize]| super::fall(c, n, f(bad));
        let both = "RTX 4090: stream: broken; Radeon 8060S: stream: broken";
        assert!(matches!(fall(0..3, &[0]), Ok((1, Some(w))) if w == "RTX 4090: stream: broken"));
        assert!(matches!(fall(0..3, &[]), Ok((0, None))));
        assert!(matches!(fall(0..3, &[0, 1]), Ok((2, Some(w))) if w == both));
        assert!(matches!(fall(0..1, &[0]), Err(Error::Bad("broken"))));
        assert!(matches!(fall(0..2, &[0, 1]), Err(Error::Gpu(w)) if w == both));
        assert!(matches!(fall(0..0, &[]), Err(Error::Gpu(w)) if w == "no GPU to try"));
        use wgpu::DeviceType as D;
        let mut t = [
            D::Cpu,
            D::VirtualGpu,
            D::Other,
            D::IntegratedGpu,
            D::DiscreteGpu,
        ];
        t.sort_by_key(|&t| super::rank(t));
        assert_eq!(
            t,
            [
                D::DiscreteGpu,
                D::IntegratedGpu,
                D::Other,
                D::VirtualGpu,
                D::Cpu
            ]
        );
    }

    /// The order `Gpu::first` tries the adapters in: without a pick the default (wgpu's high-performance one) first,
    /// then by rank; a pick first, then the others as without it. So a GPU picked in Settings (`PREFER`) whose device
    /// fails falls back to the next as Automatic would take it, its error kept for the Passed over row; `--gpu`'s pick
    /// is handed over alone and fails with its own error, which stops the start.
    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn prefer() {
        use super::Error;
        use wgpu::DeviceType as D;
        let a = [
            ("RTX 4090", D::DiscreteGpu),
            ("llvmpipe", D::Cpu),
            ("Radeon 8060S", D::IntegratedGpu),
            ("Arc B580", D::DiscreteGpu),
        ]
        .map(|(n, t)| wgpu::AdapterInfo {
            name: n.into(),
            ..wgpu::AdapterInfo::new(t, wgpu::Backend::Vulkan)
        });
        let order = |d: usize| {
            let mut v: Vec<usize> = (0..a.len()).collect();
            v.sort_by_key(|&k| super::place(&a[k], &a[d]));
            v
        };
        assert_eq!(order(0), [0, 3, 2, 1], "Automatic");
        assert_eq!(order(2), [2, 0, 3, 1], "the Radeon picked");
        assert_eq!(order(3), [3, 0, 2, 1], "the Arc picked");
        let n = |k: &usize| a[*k].name.clone();
        let no = |bad: usize| {
            move |k: usize| match k == bad {
                true => Err(Error::Gpu("its device did not open".into())),
                false => Ok(k),
            }
        };
        let w = "Radeon 8060S: GPU setup: its device did not open";
        assert!(matches!(super::fall(order(2), n, no(2)), Ok((0, Some(p))) if p == w));
        assert!(matches!(super::fall(order(2), n, no(0)), Ok((2, None))));
        let w = "RTX 4090: GPU setup: its device did not open";
        assert!(matches!(super::fall(order(0), n, no(0)), Ok((3, Some(p))) if p == w));
        assert!(
            matches!(super::fall([2], n, no(2)), Err(Error::Gpu(e)) if e == "its device did not open")
        );
    }
}
