//! The ring against a second D3D11 device on the same adapter, which stands in for OBS's: it opens each image by its
//! share handle, as `gs_texture_open_shared` does, and reads it back.
use super::*;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_STAGING,
    },
};

const W: u32 = 640;
const H: u32 = 322;

/// Pixel (x, y) of frame `f` as BGRA bytes: its alpha takes every value, 0 with a colour too.
fn px(f: u32, x: u32, y: u32) -> [u8; 4] {
    [x + f, y * 3 + f, x ^ y, x * 5 + y].map(|v| v as u8)
}

fn wait(d: &Done) {
    let t = Instant::now();
    while !d.ready().unwrap() {
        assert!(t.elapsed() < Duration::from_secs(5), "not done in 5 s");
        thread::yield_now();
    }
}

/// The texture `kmt` names, opened and read on `d`: its size and format, its rows without padding.
fn read(d: &ID3D11Device, c: &ID3D11DeviceContext, kmt: Kmt) -> (D3D11_TEXTURE2D_DESC, Vec<u8>) {
    let mut t: Option<ID3D11Texture2D> = None;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        d.OpenSharedResource(HANDLE(kmt.raw() as usize as _), &mut t)
            .expect("OpenSharedResource");
        let t = t.unwrap();
        t.GetDesc(&mut desc);
        let s = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut st = None;
        d.CreateTexture2D(&s, None, Some(&mut st)).unwrap();
        let st: ID3D11Texture2D = st.unwrap();
        c.CopyResource(&st, &t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let row = |y: u32| {
            let p = m.pData.cast::<u8>().add((y * m.RowPitch) as usize);
            std::slice::from_raw_parts(p, desc.Width as usize * 4)
        };
        let b = (0..desc.Height).flat_map(row).copied().collect();
        c.Unmap(&st, 0);
        (desc, b)
    }
}

/// Every image, twice (the second time taken back from the external queue): what wgpu wrote is what the other device
/// reads once `Done` is ready, alpha and all; and the frame's fields name the adapter and each image.
#[test]
fn ring() {
    let g = Gpu::new().expect("GPU");
    let mut r = Ring::new(&g, W, H, 3).unwrap();
    assert_eq!(r.next(|_| false), Some(0));
    assert_eq!(r.next(|i| i == 1), Some(2));
    assert_eq!(r.next(|_| true), None);
    let luid = check(&g).unwrap();
    let (d, c) = device(luid).unwrap();
    for f in 0..6u32 {
        let img = &r.imgs[f as usize % 3];
        let b: Vec<u8> = (0..H)
            .flat_map(|y| (0..W).flat_map(move |x| px(f, x, y)))
            .collect();
        img.acquire(&g);
        g.queue.write_texture(
            img.tex.as_image_copy(),
            &b,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 4),
                rows_per_image: None,
            },
            img.tex.size(),
        );
        wait(&img.release(&g, &thread::current()).unwrap());
        let (desc, got) = read(&d, &c, img.kmt);
        assert_eq!(
            (desc.Width, desc.Height, desc.Format),
            (W, H, DXGI_FORMAT_B8G8R8A8_UNORM)
        );
        let bad = b.iter().zip(&got).filter(|(a, b)| a != b).count();
        assert_eq!(bad, 0, "frame {f}: {bad} wrong bytes");
        assert_eq!(obs::luid(&img.layout()), luid);
    }
    let mut n: Vec<_> = r.imgs.iter().map(|i| i.layout().off[2]).collect();
    n.extend(
        Ring::new(&g, W, H, 2)
            .unwrap()
            .imgs
            .iter()
            .map(|i| i.serial),
    );
    n.sort_unstable();
    n.dedup();
    assert_eq!(n.len(), 5, "a number given twice");
}

/// The waiter unparks the thread given once the frame is done, and rings that go with a frame under way neither hang
/// nor trip the driver.
#[test]
fn wakes() {
    let g = Gpu::new().expect("GPU");
    for _ in 0..20 {
        let r = Ring::new(&g, W, H, 1).unwrap();
        r.imgs[0].acquire(&g);
        let d = r.imgs[0].release(&g, &thread::current()).unwrap();
        let t = Instant::now();
        while !d.ready().unwrap() {
            thread::park_timeout(Duration::from_secs(5));
        }
        assert!(t.elapsed() < Duration::from_secs(4), "never woken");
        r.imgs[0].acquire(&g);
        let d = r.imgs[0].release(&g, &thread::current()).unwrap();
        drop(r);
        wait(&d);
    }
}
