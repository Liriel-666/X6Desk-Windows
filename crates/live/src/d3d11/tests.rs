//! The ring against a second D3D11 device on the same adapter, which stands in for OBS's: it opens each image by its
//! share handle, as `gs_texture_open_shared` does, and reads it back.
use super::*;
use std::time::{Duration, Instant};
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
    let rd = Reader::new(&g).unwrap();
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
        let (got, w) = rd.read(img.kmt.raw()).unwrap();
        assert_eq!((w, got.len()), (W, b.len()));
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
