use crate::decode::RenderedImage;
use crate::display;
use lcms2::{ColorSpaceSignature, Intent, PixelFormat, Profile, Transform};
use std::sync::{Arc, Weak};
use winit::monitor::MonitorHandle;
use winit::window::Window;

#[cfg(target_endian = "little")]
const FRAME_FORMAT: PixelFormat = PixelFormat::BGRA_8;
#[cfg(target_endian = "big")]
const FRAME_FORMAT: PixelFormat = PixelFormat::ARGB_8;

struct PresentedFrame {
    source: Weak<RenderedImage>,
    converted: Option<RenderedImage>,
}

pub struct ColourManagement {
    srgb: Profile,
    monitor: Option<MonitorHandle>,
    display_icc: Option<Vec<u8>>,
    display: Option<Profile>,
    presented: Option<PresentedFrame>,
}

impl ColourManagement {
    pub fn new() -> Self {
        Self {
            srgb: Profile::new_srgb(),
            monitor: None,
            display_icc: None,
            display: None,
            presented: None,
        }
    }

    pub fn update_display(&mut self, window: &Window, force: bool) -> bool {
        let monitor = window.current_monitor();
        if !force && self.monitor == monitor {
            return false;
        }
        self.monitor = monitor;
        let icc = display::icc_profile(window, self.monitor.as_ref());
        if self.display_icc == icc {
            return false;
        }
        self.display = icc
            .as_deref()
            .and_then(|icc| Profile::new_icc(icc).ok())
            .filter(|p| p.color_space() == ColorSpaceSignature::RgbData);
        self.display_icc = icc;
        self.presented = None;
        true
    }

    fn convert(&self, frame: &RenderedImage) -> Option<RenderedImage> {
        let display = self.display.as_ref().unwrap_or(&self.srgb);
        let src = frame
            .icc_profile
            .as_deref()
            .and_then(|icc| Profile::new_icc(icc).ok());
        let px = src
            .as_ref()
            .and_then(|src| convert_pixels(frame, src, display))
            .or_else(|| {
                self.display.as_ref()?;
                convert_pixels(frame, src.as_ref()?, &self.srgb)
            })
            .or_else(|| convert_pixels(frame, &self.srgb, self.display.as_ref()?))?;
        Some(RenderedImage {
            w: frame.w,
            h: frame.h,
            px,
            icc_profile: None,
        })
    }

    pub fn frame<'a>(&'a mut self, frame: &'a Arc<RenderedImage>) -> &'a RenderedImage {
        if self.display.is_none() && frame.icc_profile.is_none() {
            self.presented = None;
            return frame;
        }
        if !self
            .presented
            .as_ref()
            .is_some_and(|last| std::ptr::eq(last.source.as_ptr(), frame.as_ref()))
        {
            self.presented = Some(PresentedFrame {
                source: Arc::downgrade(frame),
                converted: self.convert(frame),
            });
        }
        self.presented
            .as_ref()
            .and_then(|last| last.converted.as_ref())
            .unwrap_or(frame)
    }
}

fn convert_pixels(frame: &RenderedImage, src: &Profile, dst: &Profile) -> Option<Vec<u32>> {
    let mut px = vec![0; frame.px.len()];
    let intent = Intent::RelativeColorimetric;
    match src.color_space() {
        ColorSpaceSignature::RgbData => {
            Transform::new(src, FRAME_FORMAT, dst, FRAME_FORMAT, intent)
                .ok()?
                .transform_pixels(&frame.px, &mut px)
        }
        // The decoder expands grey pixels to RGB, but the profile still takes one channel.
        ColorSpaceSignature::GrayData => {
            let grey: Vec<u8> = frame.px.iter().map(|p| p.to_le_bytes()[0]).collect();
            Transform::new(src, PixelFormat::GRAY_8, dst, FRAME_FORMAT, intent)
                .ok()?
                .transform_pixels(&grey, &mut px);
        }
        _ => return None,
    }
    Some(px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{self, FitParams};
    use lcms2::{CIExyY, CIExyYTRIPLE, ToneCurve};
    use std::borrow::Cow;

    fn linear_srgb() -> Profile {
        let xy = |x, y| CIExyY { x, y, Y: 1.0 };
        let white = xy(0.3127, 0.3290);
        let primaries = CIExyYTRIPLE {
            Red: xy(0.640, 0.330),
            Green: xy(0.300, 0.600),
            Blue: xy(0.150, 0.060),
        };
        let linear = ToneCurve::new(1.0);
        Profile::new_rgb(&white, &primaries, &[&linear; 3]).unwrap()
    }

    #[test]
    fn test_convert_embedded_profile_to_srgb() {
        let mut png = Vec::new();
        let mut info = png::Info::with_size(1, 1);
        info.color_type = png::ColorType::Rgb;
        info.icc_profile = Some(Cow::Owned(linear_srgb().icc().unwrap()));
        png::Encoder::with_info(&mut png, info)
            .unwrap()
            .write_header()
            .unwrap()
            .write_image_data(&[128, 64, 0])
            .unwrap();

        let img = decode::decode(&png, None).unwrap();
        let params = FitParams {
            w: 1,
            h: 1,
            upscale: false,
            turns: 1,
        };
        let frame = Arc::new(decode::fit(&img, params).unwrap());
        assert_eq!(ColourManagement::new().frame(&frame).px, [0xbc8900]);
        assert_eq!(frame.px, [0x804000]);
    }

    #[test]
    fn test_convert_untagged_and_invalid_profiles_to_display() {
        let mut colour = ColourManagement::new();
        colour.display = Some(linear_srgb());
        for icc_profile in [None, Some(Arc::from(b"invalid ICC".as_slice()))] {
            let frame = Arc::new(RenderedImage {
                w: 1,
                h: 1,
                px: vec![0xbc8900],
                icc_profile,
            });
            let converted = colour.frame(&frame);
            assert_eq!(converted.px, [0x804000]);
        }
    }
}
