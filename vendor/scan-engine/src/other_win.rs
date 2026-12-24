//! Pictures of other kinds, opened by Windows itself: TIFF, BMP, GIF, and HEIC where Windows knows it.

use crate::picture::MOST_SIDE;
use crate::{Picture, Trouble};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

/// The picture, upright already.
pub(crate) fn open(file: &[u8]) -> Result<(Picture, u16), Trouble> {
    let no = |e: windows::core::Error| Trouble::NotAPicture(if e.message().is_empty() { "this kind of file is not known".into() } else { e.message() });
    let stream = InMemoryRandomAccessStream::new().map_err(no)?;
    let decoder = (|| {
        let w = DataWriter::CreateDataWriter(&stream)?;
        w.WriteBytes(file)?;
        w.StoreAsync()?.join()?;
        w.DetachStream()?;
        stream.Seek(0)?;
        BitmapDecoder::CreateAsync(&stream)?.join()
    })()
    .map_err(|_| Trouble::NotAPicture("this kind of file is not known".into()))?;
    let several = decoder.FrameCount().unwrap_or(1) > 1 && decoder.DecoderInformation().and_then(|i| i.CodecId()).ok() == BitmapDecoder::TiffDecoderId().ok();
    let small = || decoder.GetFrameAsync(1).and_then(|f| f.join()).and_then(|f| f.PixelWidth()).unwrap_or(0) * 2 < decoder.PixelWidth().unwrap_or(0);
    if several && !small() {
        return Err(Trouble::NotAPicture("it has several pages, and only single pictures can be opened".into()));
    }
    let (w, h) = (decoder.OrientedPixelWidth().map_err(no)?, decoder.OrientedPixelHeight().map_err(no)?);
    if w == 0 || h == 0 || w as usize > MOST_SIDE || h as usize > MOST_SIDE {
        return Err(Trouble::NotAPicture("it is too large".into()));
    }
    let dpi = decoder.DpiX().unwrap_or(0.) as f32;
    // Windows turns the colours of an iPhone's photo into ordinary ones by itself, but still says that they are
    // the iPhone's. Doing it again makes them too strong.
    let heic = decoder.DecoderInformation().and_then(|i| i.CodecId()).ok() == BitmapDecoder::HeifDecoderId().ok();
    let colours = if heic { ColorManagementMode::DoNotColorManage } else { ColorManagementMode::ColorManageToSRgb };
    let data = (|| {
        let t = BitmapTransform::new()?;
        decoder
            .GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::RespectExifOrientation, colours)?
            .join()?
            .DetachPixelData()
    })()
    .map_err(no)?;
    if data.len() < w as usize * h as usize * 4 {
        return Err(Trouble::NotAPicture("it is damaged".into()));
    }
    let grey = data.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
    // White paper under it, for pictures one can see through.
    let on_white = |p: &[u8], i: usize| p[i].saturating_add(255 - p[3]);
    let pixels = if grey { data.chunks_exact(4).map(|p| on_white(p, 0)).collect() } else { data.chunks_exact(4).flat_map(|p| [on_white(p, 0), on_white(p, 1), on_white(p, 2)]).collect() };
    Ok((Picture { width: w, height: h, colour: !grey, dpi, pixels }, 1))
}
