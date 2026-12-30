//! Still HEIF containers. HEIC and HEIF use HEVC, AVIF uses AV1.
use super::{Format, Source, jpeg_webp::Raster};
use anyhow::{Context, Result, ensure};
use heifer::{EncodeCodec, EncodeFormat, EncodeOptions, EncodeSpeed, FileKind, Options};
use image::ColorType;

pub(super) fn decode(bytes: &[u8], format: Format, source: Source, exact: bool) -> Result<Raster> {
    let info =
        heifer::read_info(bytes).with_context(|| format!("无法读取 {} 文件头", format.name()))?;
    ensure!(
        info.has_primary_image && !info.has_sequence && info.kind != FileKind::Sequence,
        "暂不处理动态图片或照片序列，避免丢帧"
    );
    ensure!(
        format.is_heif() && (info.kind == FileKind::Avif) == (format == Format::Avif),
        "图片内容与扩展名不符，请检查 HEIC、HEIF 或 AVIF 格式"
    );
    source.check_dimensions(info.width, info.height)?;
    ensure!(
        !exact || info.bit_depth <= 8,
        "高位深照片无法无损转为 8 位，请选用其他压缩模式"
    );
    let file = heifer::HeifFile::parse(bytes).context("无法解析图片容器")?;
    ensure!(
        file.top_level_image_ids().len() == 1,
        "多图文件已跳过，避免丢失其他照片"
    );
    let icc = file.icc_profile(file.primary_id)?.map(<[u8]>::to_vec);
    let options = match source {
        Source::Local => Options::new(),
        Source::Upload => Options::new()
            .with_max_pixels(Source::UPLOAD_PIXELS)
            .with_max_memory_bytes(Source::UPLOAD_PIXELS * 16)
            .with_max_threads(2),
    };
    // The decoder applies container rotation, mirror and crop. Do not apply EXIF
    // orientation again. Keep tagged RGB samples, convert nclx-only data to sRGB.
    let decoded = if icc.is_some() {
        heifer::decode_rgba8(bytes, &options)
    } else {
        heifer::decode_srgb_rgba8(bytes, &options)
    }
    .with_context(|| format!("无法解码 {} 静态图片或色彩空间", format.name()))?;
    ensure!(
        (decoded.width, decoded.height) == (info.width, info.height),
        "图片显示尺寸校验失败"
    );
    Ok(Raster {
        width: decoded.width,
        height: decoded.height,
        color: ColorType::Rgba8,
        pixels: decoded.data,
        icc,
        exif: None,
        xmp: None,
    })
}

impl Raster {
    pub(super) fn encode_heif(
        &self,
        dst: Format,
        sampling: EncodeFormat,
        quality: u8,
    ) -> Result<Vec<u8>> {
        let codec = match dst {
            Format::Avif => EncodeCodec::Av1,
            Format::Heic | Format::Heif => EncodeCodec::Hevc,
            _ => unreachable!(),
        };
        let options = EncodeOptions::new()
            .with_codec(codec)
            .with_format(sampling)
            .with_speed(EncodeSpeed::Fast)
            .with_quality(quality);
        let output = if let Some(profile) = &self.icc {
            let mut metadata = heifer::Metadata::new();
            metadata.icc_profile = Some(profile.clone());
            let samples = self
                .pixels
                .chunks_exact(self.color.bytes_per_pixel() as usize)
                .flat_map(|v| [v[0], v[1], v[2], v.get(3).copied().unwrap_or(255)].map(u16::from))
                .collect();
            let image = heifer::Image::new(
                self.width,
                self.height,
                8,
                self.color == ColorType::Rgba8
                    && self.pixels.as_chunks::<4>().0.iter().any(|v| v[3] != 255),
                samples,
            );
            heifer::encode_with_metadata(&image, &metadata, &options)
        } else if self.color == ColorType::Rgb8 {
            heifer::encode_rgb8(self.width, self.height, &self.pixels, &options)
        } else {
            heifer::encode_rgba8(self.width, self.height, &self.pixels, &options)
        };
        output.with_context(|| format!("{} 编码失败", dst.name()))
    }
}

/// Browsers that lack a native HEIC decoder can still show a full-resolution
/// comparison. The downloadable file is always the original encoded payload.
pub fn preview_png(bytes: &[u8], format: Format, source: Source) -> Result<Vec<u8>> {
    let image = decode(bytes, format, source, false)?;
    let mut info = png::Info::with_size(image.width, image.height);
    info.icc_profile = image.icc.map(Into::into);
    info.color_type = png::ColorType::Rgba;
    let mut result = Vec::new();
    let mut encoder = png::Encoder::with_info(&mut result, info)?;
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.pixels)?;
    writer.finish()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Mode, process};

    const FORMATS: [Format; 3] = [Format::Heic, Format::Heif, Format::Avif];

    #[test]
    fn transparent_lossless_exports_and_previews_match_source() -> Result<()> {
        let input = include_bytes!("../../assets/yangmei-96.png");
        let src = crate::codec::decode(input)?;
        for format in FORMATS {
            let result = process(input, Format::Png, Mode::Lossless, Some(format))?;
            assert_eq!(result.score, Some(100.));
            let info = heifer::read_info(&result.bytes)?;
            assert!(info.has_alpha);
            assert_eq!(info.kind == FileKind::Avif, format == Format::Avif);
            let preview = preview_png(&result.bytes, format, Source::Upload)?;
            assert_eq!(crate::codec::decode(&preview)?.pixels, src.pixels);
            let png = process(&result.bytes, format, Mode::Lossless, Some(Format::Png))?;
            assert_eq!(crate::codec::decode(&png.bytes)?.pixels, src.pixels);
        }
        Ok(())
    }

    #[test]
    fn static_formats_round_trip_at_original_odd_dimensions() -> Result<()> {
        let pixels: Vec<_> = (0..65 * 49)
            .flat_map(|i| [(i % 65 * 3) as u8, (i / 65 * 4) as u8, 128])
            .collect();
        let src = heifer::encode_rgb8(65, 49, &pixels, &EncodeOptions::new().with_quality(98))?;
        for from in FORMATS {
            let input = if from == Format::Avif {
                process(&src, Format::Heic, Mode::High, Some(from))?.bytes
            } else {
                src.clone()
            };
            for to in FORMATS {
                let out = process(&input, from, Mode::Balanced, Some(to))?;
                if to == from {
                    assert!(out.bytes.len() <= input.len());
                }
                assert!(
                    out.bytes == input
                        || out.score.is_some_and(|s| s >= Mode::Balanced.min_score())
                );
                let decoded = decode(&out.bytes, to, Source::Local, false)?;
                assert_eq!((decoded.width, decoded.height), (65, 49));
            }
        }
        Ok(())
    }

    #[test]
    fn sequences_bad_inputs_and_disguised_files_are_not_flattened() -> Result<()> {
        let frame = heifer::Image::filled(32, 32, 8, [42, 80, 105, 255]);
        let options = EncodeOptions::new();
        let still = heifer::encode(&frame, &options)?;
        assert!(process(&still, Format::Avif, Mode::Balanced, None).is_err());
        let animation = heifer::encode_sequence(&[frame.clone(), frame], &[0.1, 0.1], &options)?;
        assert!(process(&animation, Format::Heic, Mode::Balanced, Some(Format::Jpeg)).is_err());
        for format in FORMATS {
            assert!(process(b"invalid", format, Mode::Balanced, None).is_err());
        }
        Ok(())
    }
}
