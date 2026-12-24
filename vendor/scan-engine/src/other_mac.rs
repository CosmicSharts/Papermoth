//! Pictures of other kinds, opened by the Mac itself: HEIC from a phone, TIFF, WebP and more.

use crate::picture::MOST_SIDE;
use crate::{Picture, Trouble};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSDictionary, NSNumber, NSRect, NSString, ns_string};
use std::ffi::c_void;

type Ref = *mut c_void;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> Ref;
    fn CGImageSourceGetCount(source: Ref) -> usize;
    fn CGImageSourceCreateImageAtIndex(source: Ref, index: usize, options: *const c_void) -> Ref;
    fn CGImageSourceCopyPropertiesAtIndex(source: Ref, index: usize, options: *const c_void) -> *mut NSDictionary<NSString, AnyObject>;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> Ref;
    fn CGColorSpaceGetModel(space: Ref) -> i32;
    fn CGColorSpaceRelease(space: Ref);
    fn CGImageGetWidth(image: Ref) -> usize;
    fn CGImageGetHeight(image: Ref) -> usize;
    fn CGImageGetColorSpace(image: Ref) -> Ref;
    fn CGImageRelease(image: Ref);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, space: Ref, info: u32) -> Ref;
    fn CGContextDrawImage(context: Ref, to: NSRect, image: Ref);
    fn CGContextRelease(context: Ref);
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(thing: *const c_void);
}

/// Lets go of what was made.
struct Held(Ref, unsafe extern "C" fn(Ref));
impl Held {
    fn new(r: Ref, free: unsafe extern "C" fn(Ref)) -> Option<Self> {
        (!r.is_null()).then_some(Self(r, free))
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: not null, ours, and let go of once.
        unsafe { (self.1)(self.0) }
    }
}
unsafe extern "C" fn free_source(r: Ref) {
    // SAFETY: a CoreFoundation object.
    unsafe { CFRelease(r) }
}

/// The picture and how it was held: the number that cameras write into their files.
pub(crate) fn open(file: &[u8]) -> Result<(Picture, u16), Trouble> {
    let unknown = || Trouble::NotAPicture("this kind of file is not known".into());
    autoreleasepool(|_| {
        // SAFETY: the bytes outlive everything made here. Sizes match the buffer, and each thing made is
        // let go of once.
        unsafe {
            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytesNoCopy: file.as_ptr().cast_mut().cast::<c_void>(), length: file.len(), freeWhenDone: false];
            let source = Held::new(CGImageSourceCreateWithData(Retained::as_ptr(&data).cast(), std::ptr::null()), free_source).ok_or_else(unknown)?;
            let facts = |n: usize| Retained::from_raw(CGImageSourceCopyPropertiesAtIndex(source.0, n, std::ptr::null()));
            let number = |d: &Option<Retained<NSDictionary<NSString, AnyObject>>>, key: &NSString| -> f64 {
                d.as_ref().and_then(|d| d.objectForKey(key)).and_then(|v| v.downcast::<NSNumber>().ok()).map_or(0., |n| n.doubleValue())
            };
            let first = facts(0);
            let wide = ns_string!("PixelWidth");
            // A file of several pages, and not only a small picture of the first one beside it.
            let moving = file.starts_with(b"GIF8") || file.starts_with(b"RIFF") || file.get(4..8) == Some(b"ftyp");
            if !moving && CGImageSourceGetCount(source.0) > 1 && number(&facts(1), wide) > number(&first, wide) / 2. {
                return Err(Trouble::NotAPicture("it has several pages, and only single pictures can be opened".into()));
            }
            let image = Held::new(CGImageSourceCreateImageAtIndex(source.0, 0, std::ptr::null()), CGImageRelease).ok_or_else(unknown)?;
            let (w, h) = (CGImageGetWidth(image.0), CGImageGetHeight(image.0));
            if w == 0 || h == 0 || w > MOST_SIDE || h > MOST_SIDE {
                return Err(Trouble::NotAPicture("it is too large".into()));
            }
            // Number 0: only greys.
            let grey = CGColorSpaceGetModel(CGImageGetColorSpace(image.0)) == 0;
            let space = Held::new(CGColorSpaceCreateWithName(kCGColorSpaceSRGB), CGColorSpaceRelease).ok_or_else(unknown)?;
            // White paper under it, for pictures one can see through.
            let mut buf = vec![255u8; w * h * 4];
            {
                // 5: red, green, blue, and a byte that means nothing.
                let c = Held::new(CGBitmapContextCreate(buf.as_mut_ptr().cast(), w, h, 8, w * 4, space.0, 5), CGContextRelease).ok_or_else(unknown)?;
                CGContextDrawImage(c.0, NSRect::new(Default::default(), objc2_foundation::NSSize::new(w as f64, h as f64)), image.0);
            }
            let pixels = if grey { buf.iter().step_by(4).copied().collect() } else { buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect() };
            let dpi = number(&first, ns_string!("DPIWidth")) as f32;
            Ok((Picture { width: w as u32, height: h as u32, colour: !grey, dpi, pixels }, number(&first, ns_string!("Orientation")) as u16))
        }
    })
}

#[cfg(test)]
mod tests {
    use crate::{Picture, Trouble};
    use std::process::Command;

    /// The files are made with `sips`, which is on every Mac.
    #[test]
    fn what_the_mac_can_open() {
        let dir = std::env::temp_dir().join(format!("other-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (640, 400);
        let shade = |x: u32, y: u32| if x < 320 { [200, 30, 40] } else if y < 200 { [250, 250, 250] } else { [20, 60, 180] };
        let pixels = (0..h).flat_map(|y| (0..w).flat_map(move |x| shade(x, y))).collect();
        std::fs::write(dir.join("a.png"), Picture { width: w, height: h, colour: true, dpi: 300., pixels }.to_png()).unwrap();
        for kind in ["heic", "tiff", "gif", "bmp"] {
            let to = dir.join(format!("a.{kind}"));
            let done = Command::new("/usr/bin/sips").args(["-s", "format", kind]).arg(dir.join("a.png")).arg("--out").arg(&to).output().unwrap();
            assert!(done.status.success(), "{kind}: {}", String::from_utf8_lossy(&done.stderr));
            let p = Picture::open(&std::fs::read(&to).unwrap()).unwrap();
            assert_eq!((p.width, p.height, p.colour), (w, h, true), "{kind}");
            for (x, y) in [(100, 100), (500, 60), (500, 340)] {
                let at = (y * w + x) as usize * 3;
                let off = (0..3).map(|c| p.pixels[at + c].abs_diff(shade(x, y)[c])).max().unwrap();
                assert!(off < 14, "{kind} at {x},{y}: {:?}", &p.pixels[at..at + 3]);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(Picture::open(b"only words").err(), Some(Trouble::NotAPicture("this kind of file is not known".into())));
    }
}
