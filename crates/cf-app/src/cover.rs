//! A cover is a snapshot. The source picture can change or disappear after picking it.
use cf_core::{media::ffmpeg::FfmpegInstall, MediaInfo, Time};
use std::{path::PathBuf, sync::Arc};

pub enum Input {
    File(PathBuf),
    Frame(Arc<FfmpegInstall>, PathBuf, Arc<MediaInfo>, Time),
}

#[derive(Clone)]
pub enum Attachment {
    Custom(Arc<tempfile::TempDir>),
    Original(PathBuf, u32),
}

pub struct Snapshot {
    pub folder: Arc<tempfile::TempDir>,
    pub preview: egui::ColorImage,
}

pub fn prepare(input: Input) -> Result<Snapshot, String> {
    let folder = Arc::new(tempfile::tempdir().map_err(|e| e.to_string())?);
    let path = match input {
        Input::File(path) => path,
        Input::Frame(engine, path, info, time) => {
            let frame = folder.path().join("frame.png");
            cf_core::media::capture::capture_frame(&engine, &path, &info, time, &frame)
                .map_err(|e| e.detail())?;
            frame
        }
    };
    let mut decoder = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    use image::ImageDecoder;
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);
    let image = if image.width().max(image.height()) > 1920 {
        image.thumbnail(1920, 1920)
    } else {
        image
    }
    .into_rgb8();
    let file = std::fs::File::create(folder.path().join("cover.jpg")).map_err(|e| e.to_string())?;
    use std::io::Write;
    let mut writer = std::io::BufWriter::new(file);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 93)
        .encode_image(&image)
        .map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    let thumb = image::imageops::thumbnail(
        &image,
        (image.width() * 320 / image.width().max(image.height())).max(1),
        (image.height() * 320 / image.width().max(image.height())).max(1),
    );
    let preview = egui::ColorImage::from_rgb(
        [thumb.width() as usize, thumb.height() as usize],
        thumb.as_raw(),
    );
    Ok(Snapshot { folder, preview })
}
