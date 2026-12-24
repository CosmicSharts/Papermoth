//! Vision, the text reader that comes with every Mac. It runs on the Mac itself; nothing is sent away.

use super::{Area, Line, Word, right_to_left, words};
use crate::{Cancel, Picture, Trouble};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSRange, NSRect, NSString};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceCreateDeviceGray() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGDataProviderCreateWithData(info: *mut c_void, data: *const c_void, size: usize, release: Option<unsafe extern "C" fn(*mut c_void, *const c_void, usize)>) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn CGImageCreate(w: usize, h: usize, bits: usize, bits_per_pixel: usize, row: usize, space: *mut c_void, info: u32, provider: *mut c_void, decode: *const f64, smooth: bool, intent: i32) -> *mut c_void;
    fn CGImageRelease(image: *mut c_void);
}

/// A picture as the Mac wants it. It looks at our pixels and copies nothing.
struct Image<'a> {
    image: *mut c_void,
    _pixels: &'a Picture,
}
impl<'a> Image<'a> {
    fn new(p: &'a Picture) -> Option<Self> {
        let c = p.channels();
        // SAFETY: the pixels outlive the image, which borrows the picture. The sizes match the buffer.
        unsafe {
            let space = if p.colour { CGColorSpaceCreateDeviceRGB() } else { CGColorSpaceCreateDeviceGray() };
            let provider = CGDataProviderCreateWithData(std::ptr::null_mut(), p.pixels.as_ptr().cast(), p.pixels.len(), None);
            let image = CGImageCreate(p.width as usize, p.height as usize, 8, 8 * c, p.stride(), space, 0, provider, std::ptr::null(), true, 0);
            CGDataProviderRelease(provider);
            CGColorSpaceRelease(space);
            (!image.is_null()).then_some(Image { image, _pixels: p })
        }
    }
}
impl Drop for Image<'_> {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once.
        unsafe { CGImageRelease(self.image) }
    }
}

/// Something that may be told to stop from another thread. Vision allows that for its requests.
struct Request(Retained<AnyObject>);
// SAFETY: only `cancel` is called from the other thread, which is what it is for.
unsafe impl Send for Request {}
unsafe impl Sync for Request {}

fn request() -> Retained<AnyObject> {
    // SAFETY: a plain object without arguments; levels and flags are those of the header.
    unsafe {
        let r: Retained<AnyObject> = msg_send![class!(VNRecognizeTextRequest), new];
        // 0: accurate. 1: fast.
        let _: () = msg_send![&*r, setRecognitionLevel: 0isize];
        let _: () = msg_send![&*r, setUsesLanguageCorrection: true];
        r
    }
}

fn known(r: &AnyObject) -> Vec<String> {
    // SAFETY: returns an array of strings, or nothing and an error.
    let list: Result<Retained<NSArray<NSString>>, Retained<NSError>> = unsafe { msg_send![r, supportedRecognitionLanguagesAndReturnError: _] };
    list.map(|l| l.iter().map(|s| s.to_string()).collect()).unwrap_or_default()
}

pub(super) fn languages() -> Result<Vec<String>, Trouble> {
    autoreleasepool(|_| {
        let mut v: Vec<String> = known(&request()).iter().filter_map(|l| l.split('-').next().map(str::to_string)).collect();
        v.sort();
        v.dedup();
        Ok(v)
    })
}

/// Now and then the Mac's reader does not start, mostly when the computer is very busy and several
/// programs ask for it at the same moment. A little later it does.
pub(super) fn read(p: &Picture, codes: &[String], cancel: &Cancel) -> Result<Vec<Line>, Trouble> {
    // After a restart, on a busy Mac, it can refuse for a while: it is still being prepared.
    for ms in [300, 1500, 4000, 10000, 15000] {
        let mut failed = false;
        let r = once(p, codes, cancel, &mut failed);
        if !failed {
            return r;
        }
        cancel.sleep(std::time::Duration::from_millis(ms))?;
    }
    once(p, codes, cancel, &mut false)
}

/// `failed` is set when it is worth trying again.
fn once(p: &Picture, codes: &[String], cancel: &Cancel, failed: &mut bool) -> Result<Vec<Line>, Trouble> {
    let cannot = |why: &str| Trouble::CannotRead(why.to_string());
    autoreleasepool(|_| {
        let r = request();
        let all = known(&r);
        // The first entry for a language is its usual one.
        let mine: Vec<Retained<NSString>> = codes.iter().filter_map(|c| all.iter().find(|l| l.split('-').next() == Some(c.as_str()))).map(|l| NSString::from_str(l)).collect();
        if mine.is_empty() {
            return Err(cannot("this Mac cannot read these languages"));
        }
        let several = mine.len() > 1;
        let mine = NSArray::from_retained_slice(&mine);
        let image = Image::new(p).ok_or_else(|| cannot("the picture has no pixels"))?;
        // SAFETY: the types are those of the headers; the image lives until the end of this block.
        let handler: Retained<AnyObject> = unsafe {
            let _: () = msg_send![&*r, setRecognitionLanguages: &*mine];
            // With one language there is nothing to find out.
            let _: () = msg_send![&*r, setAutomaticallyDetectsLanguage: several];
            let options: Retained<NSDictionary> = NSDictionary::new();
            let h: *mut AnyObject = msg_send![class!(VNImageRequestHandler), alloc];
            let h: *mut AnyObject = msg_send![h, initWithCGImage: image.image.cast::<AnyImage>(), options: &*options];
            Retained::from_raw(h).ok_or_else(|| cannot("the Mac's text reader did not start"))?
        };
        let list = NSArray::from_slice(&[&*r]);
        let ready = AtomicBool::new(false);
        let watched = Request(r.clone());
        let done: Result<(), Retained<NSError>> = std::thread::scope(|s| {
            s.spawn(|| {
                let watched = &watched;
                while !ready.load(Relaxed) {
                    if cancel.is_cancelled() {
                        // SAFETY: meant to be called from any thread.
                        let _: () = unsafe { msg_send![&*watched.0, cancel] };
                        return;
                    }
                    std::thread::park_timeout(std::time::Duration::from_millis(40));
                }
            });
            // SAFETY: an array of requests, as asked for.
            let d = unsafe { msg_send![&*handler, performRequests: &*list, error: _] };
            ready.store(true, Relaxed);
            d
        });
        cancel.check()?;
        done.map_err(|e| {
            *failed = true;
            cannot(&e.localizedDescription().to_string())
        })?;
        // SAFETY: the results of this request are text observations.
        let found: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![&*r, results] };
        let (w, h) = (p.width as f32, p.height as f32);
        let area = |r: NSRect| Area {
            left: r.origin.x as f32 * w,
            top: (1. - r.origin.y as f32 - r.size.height as f32) * h,
            right: (r.origin.x + r.size.width) as f32 * w,
            bottom: (1. - r.origin.y as f32) * h,
        };
        let mut lines = vec![];
        for o in found.iter().flat_map(|f| f.iter()) {
            // SAFETY: see the headers of VNRecognizedTextObservation and VNRecognizedText.
            unsafe {
                let best: Retained<NSArray<AnyObject>> = msg_send![&*o, topCandidates: 1usize];
                let Some(best) = best.iter().next() else { continue };
                let text: Retained<NSString> = msg_send![&*best, string];
                let text = text.to_string();
                let certainty: f32 = msg_send![&*best, confidence];
                let whole: NSRect = msg_send![&*o, boundingBox];
                let mut list = vec![];
                for (from, len, word) in words(&text) {
                    let place: Result<Retained<AnyObject>, Retained<NSError>> = msg_send![&*best, boundingBoxForRange: NSRange::new(from, len), error: _];
                    let a = match place {
                        Ok(b) => area(msg_send![&*b, boundingBox]),
                        Err(_) => area(whole),
                    };
                    list.push(Word { text: word, area: a, certainty });
                }
                if !list.is_empty() {
                    lines.push(Line { right_to_left: right_to_left(&text), area: area(whole), certainty, words: list });
                }
            }
        }
        Ok(lines)
    })
}

/// A CGImage, so that objc2 knows what the pointer is.
#[repr(C)]
struct AnyImage {
    _private: [u8; 0],
}
// SAFETY: the name the Mac uses for it.
unsafe impl objc2::encode::RefEncode for AnyImage {
    const ENCODING_REF: objc2::encode::Encoding = objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGImage", &[]));
}
