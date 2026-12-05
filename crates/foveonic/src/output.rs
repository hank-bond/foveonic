//! Packages photographic RGB samples with destination colors and shared capture metadata.

use crate::{
    capture_metadata::{ExifOutput, Undefined},
    render::EncodedImage,
    source::{Metadata, Result},
};
use image::ImageEncoder;
use serde::{Deserialize, Serialize};
use std::io::{Seek, Write};

#[cfg(not(target_arch = "wasm32"))]
mod jxl;
/// libjxl does not build for browsers. `CAPABILITIES.jpeg_xl_export` says so up front.
#[cfg(target_arch = "wasm32")]
mod jxl {
    pub(super) fn encode(
        _: &mut impl std::io::Write,
        _: &[u16],
        _: u32,
        _: u32,
        _: crate::color_space::TiffColorSpace,
        _: super::EncodingOptions,
        _: &[u8],
    ) -> crate::source::Result<()> {
        Err("JPEG XL export is unavailable in this build".into())
    }
}
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::decode_jxl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Dng,
    Tiff,
    Jpeg,
    Png,
    Jxl,
}
/// DNG keeps the most of the capture where the build can write it.
impl Default for Format {
    fn default() -> Self {
        if Self::Dng.supported() {
            Self::Dng
        } else {
            Self::Jpeg
        }
    }
}
impl Format {
    pub const ALL: [Self; 5] = [Self::Dng, Self::Tiff, Self::Jpeg, Self::Png, Self::Jxl];
    /// Whether this build can write the format.
    pub fn supported(self) -> bool {
        use crate::platform::{Exports, CAPABILITIES};
        match self {
            Self::Dng => CAPABILITIES.exports == Exports::Folders,
            Self::Jxl => CAPABILITIES.jpeg_xl_export,
            Self::Tiff | Self::Jpeg | Self::Png => true,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Dng => "DNG",
            Self::Tiff => "TIFF",
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Jxl => "JPEG XL",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Dng => "dng",
            Self::Tiff => "tiff",
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Jxl => "jxl",
        }
    }
    pub fn from_extension(path: &std::path::Path) -> Result<Self> {
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match extension.as_str() {
            "tif" | "tiff" => Ok(Self::Tiff),
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "png" => Ok(Self::Png),
            "jxl" => Ok(Self::Jxl),
            "dng" => Ok(Self::Dng),
            _ => Err(format!("unsupported output extension: {extension}").into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TiffCompression {
    #[default]
    None,
    Lzw,
    Zip,
}
impl TiffCompression {
    pub const ALL: [Self; 3] = [Self::None, Self::Lzw, Self::Zip];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Uncompressed",
            Self::Lzw => "LZW",
            Self::Zip => "ZIP",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BitDepth {
    Eight,
    #[default]
    Sixteen,
}

/// Output preferences stay separate from photographic edits and travel with each frozen job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncodingOptions {
    pub tiff_compression: TiffCompression,
    pub jpeg_quality: u8,
    pub png_depth: BitDepth,
    pub jxl_lossless: bool,
    pub jxl_quality: u8,
    pub jxl_effort: u8,
}
impl Default for EncodingOptions {
    fn default() -> Self {
        Self {
            tiff_compression: TiffCompression::None,
            jpeg_quality: 95,
            png_depth: BitDepth::Sixteen,
            jxl_lossless: true,
            jxl_quality: 90,
            jxl_effort: 7,
        }
    }
}
impl EncodingOptions {
    pub(crate) fn jxl_lossless(self) -> bool {
        self.jxl_lossless || self.jxl_quality == 100
    }

    pub(crate) fn native_jxl(self, format: Format) -> bool {
        format == Format::Jxl && !self.jxl_lossless()
    }

    pub fn validate(self, format: Format) -> Result<()> {
        match format {
            Format::Dng => return Err("DNG requires the linear export recipe".into()),
            Format::Jpeg if !(1..=100).contains(&self.jpeg_quality) => {
                return Err("JPEG quality must be 1 through 100".into())
            }
            Format::Jxl => {
                if !(1..=11).contains(&self.jxl_effort) {
                    return Err("JPEG XL effort must be 1 through 11".into());
                }
                if !self.jxl_lossless && !(1..=100).contains(&self.jxl_quality) {
                    return Err("JPEG XL quality must be 1 through 100".into());
                }
            }
            _ => (),
        }
        Ok(())
    }
}

fn rgb_samples(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes
        .as_chunks::<{ EncodedImage::BYTES_PER_PIXEL }>()
        .0
        .iter()
        .flat_map(|pixel| {
            [0, 2, 4].map(|offset| u16::from_le_bytes([pixel[offset], pixel[offset + 1]]))
        })
}

fn repack_rgb8(bytes: &[u8], profile: &mut crate::profile::Profile) -> Vec<u8> {
    let start = web_time::Instant::now();
    let pixels = rgb_samples(bytes)
        .map(|v| ((u32::from(v) + 128) / 257) as u8)
        .collect();
    profile.record("export RGB8 repack", start);
    pixels
}

fn repack_rgb16(bytes: &[u8], profile: &mut crate::profile::Profile) -> Vec<u16> {
    let start = web_time::Instant::now();
    let pixels = rgb_samples(bytes).collect();
    profile.record("export RGB16 repack", start);
    pixels
}

/// Samples arrive as little-endian RGB16 with one padding component per pixel.
/// Encoders receive the already oriented, resized, destination-encoded image.
/// Lossy JXL uses native color signaling with a pure gamma ProPhoto transfer.
pub fn write<W: Write + Seek>(
    mut writer: W,
    image: &EncodedImage,
    format: Format,
    options: EncodingOptions,
    metadata: &Metadata,
    profile: &mut crate::profile::Profile,
) -> Result<()> {
    options.validate(format)?;
    let (bytes, space, [width, height]) = (&image.samples[..], image.color_space, image.extent);
    let count = (width as usize)
        .checked_mul(height as usize)
        .filter(|&n| n > 0)
        .ok_or("invalid output dimensions")?;
    if count.checked_mul(EncodedImage::BYTES_PER_PIXEL) != Some(bytes.len()) {
        return Err("invalid packed RGB16 output".into());
    }
    let capture = crate::capture_metadata::Capture::new(metadata);
    let start = match format {
        Format::Tiff => {
            use tiff::encoder::{compression::DeflateLevel, Compression, Predictor};
            let pixels = (options.tiff_compression != TiffCompression::None)
                .then(|| repack_rgb16(bytes, profile));
            let start = web_time::Instant::now();
            let compression = match options.tiff_compression {
                TiffCompression::None => Compression::Uncompressed,
                TiffCompression::Lzw => Compression::Lzw,
                TiffCompression::Zip => Compression::Deflate(DeflateLevel::Best),
            };
            let predictor = if options.tiff_compression == TiffCompression::None {
                Predictor::None
            } else {
                Predictor::Horizontal
            };
            let mut encoder = tiff::encoder::TiffEncoder::new(&mut writer)?
                .with_compression(compression)
                .with_predictor(predictor);
            let exif =
                capture.write_exif(&mut encoder, [width, height], ExifOutput::Tiff(space))?;
            let mut image = encoder.new_image::<tiff::encoder::colortype::RGB16>(width, height)?;
            capture.write_primary(image.encoder(), exif)?;
            image
                .encoder()
                .write_tag(tiff::tags::Tag::Unknown(34675), Undefined(space.profile()))?;
            image
                .encoder()
                .write_tag(tiff::tags::Tag::Orientation, 1_u16)?;
            image
                .encoder()
                .write_tag(tiff::tags::Tag::Software, "Foveonic GPU")?;
            if let Some(pixels) = pixels {
                image.write_data(&pixels)?;
            } else {
                let mut offset = 0;
                let mut strip = Vec::new();
                while image.next_strip_sample_count() > 0 {
                    let samples = usize::try_from(image.next_strip_sample_count())?;
                    let packed_bytes = samples / 3 * EncodedImage::BYTES_PER_PIXEL;
                    strip.clear();
                    strip.extend(rgb_samples(&bytes[offset..offset + packed_bytes]));
                    image.write_strip(&strip)?;
                    offset += packed_bytes;
                }
                image.finish()?;
            }
            start
        }
        Format::Jpeg => {
            let exif = capture.payload([width, height], ExifOutput::Jpeg(space))?;
            if exif.len() > 65_527 {
                return Err("EXIF metadata exceeds JPEG APP1 capacity".into());
            }
            let rgb8 = repack_rgb8(bytes, profile);
            let start = web_time::Instant::now();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut writer,
                options.jpeg_quality,
            );
            encoder.set_icc_profile(space.profile().to_vec())?;
            encoder.set_exif_metadata(exif)?;
            encoder.encode(&rgb8, width, height, image::ExtendedColorType::Rgb8)?;
            start
        }
        Format::Png => {
            if options.png_depth == BitDepth::Sixteen {
                let start = web_time::Instant::now();
                let mut info = png::Info::with_size(width, height);
                info.icc_profile = Some(std::borrow::Cow::Borrowed(space.profile()));
                info.exif_metadata = Some(std::borrow::Cow::Owned(
                    capture.payload([width, height], ExifOutput::Embedded(space))?,
                ));
                let mut encoder = png::Encoder::with_info(&mut writer, info)?;
                encoder.set_color(png::ColorType::Rgb);
                encoder.set_depth(png::BitDepth::Sixteen);
                encoder.set_compression(png::Compression::High);
                encoder.set_filter(png::Filter::Adaptive);
                let mut png_writer = encoder.write_header()?;
                {
                    let mut stream = png_writer.stream_writer()?;
                    let mut row = Vec::with_capacity(width as usize * 6);
                    for packed in bytes.chunks_exact(width as usize * EncodedImage::BYTES_PER_PIXEL)
                    {
                        row.clear();
                        row.extend(rgb_samples(packed).flat_map(u16::to_be_bytes));
                        stream.write_all(&row)?;
                    }
                    stream.finish()?;
                }
                png_writer.finish()?;
                start
            } else {
                use image::codecs::png::{CompressionType, FilterType, PngEncoder};
                let rgb8 = repack_rgb8(bytes, profile);
                let start = web_time::Instant::now();
                let mut encoder = PngEncoder::new_with_quality(
                    &mut writer,
                    CompressionType::Best,
                    FilterType::Adaptive,
                );
                encoder.set_icc_profile(space.profile().to_vec())?;
                encoder.set_exif_metadata(
                    capture.payload([width, height], ExifOutput::Embedded(space))?,
                )?;
                encoder.write_image(&rgb8, width, height, image::ExtendedColorType::Rgb8)?;
                start
            }
        }
        Format::Jxl => {
            let pixels = repack_rgb16(bytes, profile);
            let start = web_time::Instant::now();
            jxl::encode(
                &mut writer,
                &pixels,
                width,
                height,
                space,
                options,
                &capture.payload([width, height], ExifOutput::Embedded(space))?,
            )?;
            start
        }
        Format::Dng => unreachable!("validated photographic format"),
    };
    writer.flush()?;
    profile.record(format.label(), start);
    Ok(())
}
