//! Still HEIF containers. HEIC and HEIF use HEVC, AVIF uses AV1.
use super::{Format, Source, jpeg_webp::Raster};
use anyhow::{Context, Result, ensure};
use heifer::{EncodeCodec, EncodeFormat, EncodeOptions, EncodeSpeed, FileKind, Options};
use heifer_av1_dec::{ObuType, SequenceHeader, obus};
use heifer_isobmff::{
    boxes::{Av1Config, ColorInfo, Property},
    writer::{Av1ImageSpec, HeifWriter},
};
use image::ColorType;

fn sequence_range(data: &[u8]) -> Result<Option<bool>> {
    for obu in obus(data) {
        let obu = obu?;
        if obu.obu_type == ObuType::SequenceHeader {
            let color = SequenceHeader::parse(obu.payload)?.color;
            return Ok(color.monochrome.then_some(color.full_range));
        }
    }
    Ok(None)
}

// heifer 1.12.1 leaves standalone monochrome luma at its coded values. For
// AVIF, use the container range first, then the AV1 sequence if colr is absent.
fn limited_mono(file: &heifer::HeifFile<'_>) -> Result<bool> {
    let id = file.primary_id;
    let Some(config) = file.av1_config(id)?.filter(|c| c.monochrome) else {
        return Ok(false);
    };
    for prop in file.item_properties(id)? {
        if let Property::Color(ColorInfo::Nclx {
            full_range,
            transfer,
            ..
        }) = prop
        {
            // Keep transfer conversion and HDR tone mapping in the colour pipeline.
            return Ok(!full_range && matches!(transfer, 2 | 13));
        }
    }
    let full = match sequence_range(&config.config_obus)? {
        Some(range) => Some(range),
        None => sequence_range(&file.item_data(id)?)?,
    };
    Ok(full == Some(false))
}

fn expand_mono(mut image: heifer::Image) -> heifer::Image<u8> {
    let unit = 1u32 << (image.bit_depth - 8);
    let span = 219 * unit;
    let max = (1u32 << image.bit_depth) - 1;
    for pixel in image.data.as_chunks_mut::<4>().0 {
        let y = u32::from(pixel[0]).saturating_sub(16 * unit).min(span);
        pixel[..3].fill(((y * max + span / 2) / span) as u16);
    }
    heifer::Image::new(
        image.width,
        image.height,
        8,
        image.has_alpha,
        image.to_rgba8(),
    )
}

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
    let decoded = if format == Format::Avif && limited_mono(&file)? {
        heifer::decode_with_options(bytes, &options).map(expand_mono)
    } else if icc.is_some() {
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

// heifer 1.12 links alpha quality to colour quality. Reuse the exact AV1
// alpha item from our own lossless encode across all RGB trials. Only mux
// locally encoded items, never copy auxiliary data from an input file.
pub(super) struct AvifLayers {
    rgb: Raster,
    config: Av1Config,
    alpha: Vec<u8>,
}

impl AvifLayers {
    pub(super) fn new(p: &Raster, exact: &[u8]) -> Result<Self> {
        let file = heifer::HeifFile::parse(exact)?;
        let aux = file.auxiliary_items(file.primary_id);
        ensure!(aux.len() == 1, "AVIF 透明通道缺失");
        let config = file
            .av1_config(aux[0])?
            .filter(|c| c.monochrome)
            .context("AVIF 透明通道无效")?;
        Ok(Self {
            rgb: Raster {
                width: p.width,
                height: p.height,
                color: ColorType::Rgb8,
                pixels: p
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|v| [v[0], v[1], v[2]])
                    .collect(),
                icc: p.icc.clone(),
                exif: None,
                xmp: None,
            },
            config,
            alpha: file.item_data(aux[0])?.into_owned(),
        })
    }

    pub(super) fn encode(
        &self,
        sampling: EncodeFormat,
        quality: u8,
        speed: EncodeSpeed,
    ) -> Result<Vec<u8>> {
        let bytes = self
            .rgb
            .encode_heif(Format::Avif, sampling, quality, speed)?;
        let file = heifer::HeifFile::parse(&bytes)?;
        let id = file.primary_id;
        let (w, h) = (self.rgb.width, self.rgb.height);
        let config = file.av1_config(id)?.context("AVIF 颜色通道无效")?;
        let data = file.item_data(id)?;
        let mut spec = Av1ImageSpec::new(w, h, config, &data);
        spec.color = file
            .item_properties(id)?
            .find_map(|property| match property {
                Property::Color(color @ ColorInfo::Nclx { .. }) => Some(color.clone()),
                _ => None,
            });
        let mut writer = HeifWriter::new();
        let main = writer.add_av1_image(&spec);
        if let Some(icc) = &self.rgb.icc {
            writer.add_icc_profile(main, icc);
        }
        writer.add_av1_alpha(
            main,
            &Av1ImageSpec::new(w, h, self.config.clone(), &self.alpha),
        );
        Ok(writer.finish())
    }
}

impl Raster {
    pub(super) fn encode_heif(
        &self,
        dst: Format,
        sampling: EncodeFormat,
        quality: u8,
        speed: EncodeSpeed,
    ) -> Result<Vec<u8>> {
        let codec = match dst {
            Format::Avif => EncodeCodec::Av1,
            Format::Heic | Format::Heif => EncodeCodec::Hevc,
            _ => unreachable!(),
        };
        let options = EncodeOptions::new()
            .with_codec(codec)
            .with_format(sampling)
            .with_speed(speed)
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
    fn avif_limited_monochrome_expands_black_and_white_but_not_alpha() -> Result<()> {
        // A monochrome AV1 sequence header with no container colour override.
        let mut header = [10, 10, 0x19, 0x6a, 0x65, 0x9e, 0x3f, 0xc3, 1, 13, 9, 0x20];
        assert_eq!(sequence_range(&header)?, Some(false));
        header[11] |= 0x80;
        assert_eq!(sequence_range(&header)?, Some(true));
        assert_eq!(sequence_range(&[])?, None);
        for depth in [8, 10, 12] {
            let values = [0u16, 16, 89, 162, 235, 255];
            let samples = values
                .into_iter()
                .flat_map(|v| {
                    let luma = v << (depth - 8);
                    [luma, luma, luma, (1 << depth) - 1]
                })
                .collect();
            let mut image = heifer::Image::new(6, 1, depth, true, samples);
            image.data[3] = 1 << (depth - 1);
            let rgba = expand_mono(image);
            assert_eq!(rgba.data[3], 128);
            for (p, expected) in rgba
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .zip([0, 0, 85, 170, 255, 255])
            {
                assert_eq!(p[..3], [expected; 3]);
            }
        }
        Ok(())
    }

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
