//! The lens geometry of recorded video, shared by export, effects and the player.
use stitch::Calib;

/// The original's calibration, corrected for a lens guard where a fit applies. The player passes the main file's
/// metadata for a proxy too, so both show the same geometry; live USB carries no guard code and stays uncorrected.
pub fn recorded_calibration(m: &media::insv::Meta) -> Result<Calib, String> {
    Ok(guard_projection(m, Calib::parse(&m.calib)?))
}

/// A lens guard's refraction as a change to the recorded lens model. It is selected by the camera, the guard code
/// (metadata field 68) and the lens geometry alone: firmware, resolution and frame rate don't change the optics.
struct Correction {
    camera: &'static str,
    guard: u64,
    lens_type: u32,
    version: u32,
    side: f64,
    crop: f32,
    focal_scale: f64,
    radial_delta: f64,
    /// Lens mask field of view in degrees, narrower than the recorded one: with the longer focal length, the outermost
    /// rays would land outside the image circle.
    mask: f64,
}

// Fitted on one X6 with Premium Lens Guards and checked on its videos at 8K50, 8K30 and 4K30 under two firmware
// versions. Applied to the same camera without guards the fit is worse than the recorded model, so the guard code
// selects it; other accessories and lens geometries keep the recorded projection.
const CORRECTIONS: &[Correction] = &[Correction {
    camera: "Insta360 X6",
    guard: 5,
    lens_type: 193,
    version: 6,
    side: 7744.,
    crop: 7680.,
    focal_scale: 1.018,
    radial_delta: 0.056,
    mask: 192.,
}];

fn guard_projection(m: &media::insv::Meta, mut cal: Calib) -> Calib {
    let Some(fit) = CORRECTIONS.iter().find(|fit| {
        m.camera == fit.camera
            && m.guard_code == Some(fit.guard)
            && cal.lens_type == fit.lens_type
            && cal.version == fit.version
            && cal.side == fit.side
            && m.crop == fit.crop
    }) else {
        return cal;
    };
    // Only the layout the fit was checked on (dual fisheye, dual track reversed) and the lens model it changes.
    if m.stream == 4
        && m.category == 2
        && cal
            .lens
            .iter()
            .all(|l| matches!(&l.model, stitch::Model::Omni { d, .. } if d.len() == 13))
    {
        for lens in &mut cal.lens {
            if let stitch::Model::Omni { fx, fy, d, .. } = &mut lens.model {
                *fx *= fit.focal_scale;
                *fy *= fit.focal_scale;
                d[0] += fit.radial_delta;
            }
        }
        cal.fov = fit.mask;
    }
    cal
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guarded_video() -> media::insv::Meta {
        media::insv::Meta {
            camera: "Insta360 X6".into(),
            firmware: "v1.4.165".into(),
            category: 2,
            stream: 4,
            dimension: [3840, 3840],
            fps: 30.,
            crop: 7680.,
            guard_code: Some(5),
            ..Default::default()
        }
    }

    #[test]
    fn recorded_video_parses_before_correcting() {
        let mut m = guarded_video();
        assert!(recorded_calibration(&m).is_err());
        // Two generated v6 lens records with zero pose, translation and distortion.
        let lens = |cx| format!("2.5_7200_7200_{cx}_3872{}_15488_7744_193", "_0".repeat(19));
        m.calib = format!("2_{}_{}_{}", lens(3872), lens(11616), 6 << 16);
        let corrected = recorded_calibration(&m).unwrap();
        assert_eq!((corrected.lens_type, corrected.fov), (193, 192.));
        m.guard_code = Some(0);
        assert_eq!(recorded_calibration(&m).unwrap().fov, 200.);
    }

    #[test]
    fn premium_guard_only_affects_qualified_x6_originals() {
        use stitch::{Calib, Lens, Model};
        let d = vec![0.; 13];
        let lens = Lens {
            cx: 3872.,
            cy: 3872.,
            rot: glam::DMat3::IDENTITY.to_cols_array_2d(),
            model: Model::Omni {
                xi: 2.5,
                fx: 7200.,
                fy: 7200.,
                d,
            },
        };
        let source = Calib {
            version: 6,
            lens_type: 193,
            side: 7744.,
            fov: 200.,
            lens: [lens.clone(), lens],
        };
        let m = guarded_video();
        let corrected = guard_projection(&m, source.clone());
        let at = |c: &Calib, i, deg: f64| {
            let t = deg.to_radians();
            c.project(i, [t.sin(), 0., t.cos()])[0]
        };
        for i in 0..2 {
            assert_eq!(at(&corrected, i, 0.), at(&source, i, 0.));
            assert_eq!(corrected.fov, 192.);
            let Model::Omni { fx, fy, d, .. } = &corrected.lens[i].model else {
                panic!()
            };
            assert_eq!((*fx, *fy, d[0]), (7200. * 1.018, 7200. * 1.018, 0.056));
            assert!(at(&corrected, i, 75.) > at(&source, i, 75.));
            assert!(
                (1..=96).all(|x| at(&corrected, i, x as f64) > at(&corrected, i, x as f64 - 1.))
            );
        }
        let unchanged = |edit: &dyn Fn(&mut media::insv::Meta, &mut Calib)| {
            let (mut meta, mut raw) = (m.clone(), source.clone());
            edit(&mut meta, &mut raw);
            let other = guard_projection(&meta, raw.clone());
            assert_eq!(other.fov, raw.fov);
            for i in 0..2 {
                assert_eq!(at(&other, i, 80.), at(&raw, i, 80.));
            }
        };
        for code in [None, Some(0), Some(1), Some(6)] {
            unchanged(&|m, _| m.guard_code = code);
        }
        unchanged(&|m, _| m.camera = "Insta360 X5".into());
        unchanged(&|m, _| m.category = 6);
        unchanged(&|m, _| m.stream = 1);
        unchanged(&|m, _| m.crop = 7000.);
        // The optics don't depend on firmware, resolution or frame rate: modes not measured get the fit too.
        for (firmware, w, fps) in [
            ("v1.3.59", 3840, 50.),
            ("v1.4.165", 1920, 29.97),
            ("", 2880, 24.),
            ("v9.0.0", 3840, 60.),
        ] {
            let mut video = m.clone();
            video.firmware = firmware.into();
            video.fps = fps;
            video.dimension = [w, w];
            let cal = guard_projection(&video, source.clone());
            assert_eq!(cal.fov, corrected.fov);
            for i in 0..2 {
                assert_eq!(at(&cal, i, 80.), at(&corrected, i, 80.));
            }
            video.guard_code = Some(0);
            let bare = guard_projection(&video, source.clone());
            assert_eq!(bare.fov, source.fov);
            for i in 0..2 {
                assert_eq!(at(&bare, i, 95.), at(&source, i, 95.));
            }
        }
        unchanged(&|_, c| c.side = 5376.);
        unchanged(&|_, c| c.version = 3);
        unchanged(&|_, c| c.lens_type = 113);
    }
}
