use std::io::Cursor;

use anyhow::{Context, Result, bail, ensure};
use image::{
    ColorType, ImageDecoder,
    codecs::{jpeg::JpegDecoder, webp::WebPDecoder},
    metadata::Orientation,
};
use image_webp::{EncoderParams, WebPEncoder};
use jpeg_encoder::Encoder as JpegEncoder;

use super::{Compressed, Format, Mode, check_dimensions};

struct Raster {
    width: u32,
    height: u32,
    color: ColorType,
    pixels: Vec<u8>,
    icc: Option<Vec<u8>>,
    exif: Option<Vec<u8>>,
    xmp: Option<Vec<u8>>,
}

impl Raster {
    fn decode(bytes: &[u8], format: Format) -> Result<Self> {
        let reader = Cursor::new(bytes);
        let mut decoder: Box<dyn ImageDecoder> = match format {
            Format::Jpeg => Box::new(JpegDecoder::new(reader).context("无法读取 JPEG")?),
            Format::Webp => {
                let decoder = WebPDecoder::new(reader).context("无法读取 WebP")?;
                ensure!(
                    !decoder.has_animation(),
                    "暂不支持压缩动态 WebP，已保留原图"
                );
                Box::new(decoder)
            }
            Format::Png => unreachable!(),
        };
        let (width, height) = decoder.dimensions();
        check_dimensions(width, height)?;
        let color = decoder.color_type();
        let icc = decoder.icc_profile()?;
        let exif = decoder.exif_metadata()?;
        let xmp = if format == Format::Webp {
            decoder.xmp_metadata()?
        } else {
            None
        };
        let mut pixels = vec![0; decoder.total_bytes() as usize];
        decoder.read_image_boxed(&mut pixels)?;
        Ok(Self {
            width,
            height,
            color,
            pixels,
            icc,
            exif,
            xmp,
        })
    }

    fn orientation(&self) -> Orientation {
        self.exif
            .as_deref()
            .and_then(|exif| {
                Orientation::from_exif_chunk(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))
            })
            .unwrap_or(Orientation::NoTransforms)
    }

    fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let color = match self.color {
            ColorType::L8 => jpeg_encoder::ColorType::Luma,
            ColorType::Rgb8 => jpeg_encoder::ColorType::Rgb,
            _ => bail!("暂不支持这个 JPEG 色彩格式"),
        };
        let mut out = Vec::new();
        let mut encoder = JpegEncoder::new(&mut out, quality);
        encoder.set_optimized_huffman_tables(true);
        if let Some(icc) = &self.icc {
            // CMYK JPEGs decode to RGB. A CMYK profile cannot describe the RGB output.
            ensure!(
                icc.get(16..20) != Some(b"CMYK"),
                "暂不支持带 CMYK 色彩配置的 JPEG"
            );
            encoder.add_icc_profile(icc)?;
        }
        if let Some(exif) = &self.exif {
            let mut segment = b"Exif\0\0".to_vec();
            segment.extend_from_slice(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif));
            encoder.add_app_segment(1, segment)?;
        }
        encoder.encode(&self.pixels, self.width as u16, self.height as u16, color)?;
        Ok(out)
    }

    fn encode_webp(&self, quality: Option<u8>) -> Result<Vec<u8>> {
        let color = match self.color {
            ColorType::Rgb8 => image_webp::ColorType::Rgb8,
            ColorType::Rgba8 => image_webp::ColorType::Rgba8,
            _ => unreachable!(),
        };
        let mut out = Vec::new();
        let mut encoder = WebPEncoder::new(&mut out);
        if let Some(quality) = quality {
            let mut params = EncoderParams::default();
            params.use_lossy = true;
            params.lossy_quality = quality;
            encoder.set_params(params);
        }
        if let Some(icc) = &self.icc {
            encoder.set_icc_profile(icc.clone());
        }
        if let Some(exif) = &self.exif {
            encoder.set_exif_metadata(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif).to_vec());
        }
        if let Some(xmp) = &self.xmp {
            encoder.set_xmp_metadata(xmp.clone());
        }
        encoder.encode(&self.pixels, self.width, self.height, color)?;
        Ok(out)
    }
}

pub(super) fn compress(bytes: &[u8], format: Format, mode: Mode) -> Result<Compressed> {
    ensure!(
        format != Format::Jpeg || mode != Mode::Lossless,
        "JPEG 请使用智能压缩或小体积模式"
    );
    let image = Raster::decode(bytes, format)?;
    let (out, method) = match (format, mode) {
        (Format::Jpeg, Mode::Smart) => (
            smart(bytes.len(), 88, 82, |quality| image.encode_jpeg(quality))?,
            "JPEG 智能压缩",
        ),
        (Format::Jpeg, Mode::Compact) => (image.encode_jpeg(70)?, "JPEG 小体积"),
        (Format::Webp, Mode::Smart) => (
            smart(bytes.len(), 88, 78, |quality| {
                image.encode_webp(Some(quality))
            })?,
            "WebP 智能压缩",
        ),
        (Format::Webp, Mode::Compact) => (image.encode_webp(Some(65))?, "WebP 小体积"),
        (Format::Webp, Mode::Lossless) => (image.encode_webp(None)?, "WebP 像素无损"),
        _ => unreachable!(),
    };
    let check = Raster::decode(&out, format)?;
    ensure!(
        (check.width, check.height) == (image.width, image.height),
        "尺寸校验未通过"
    );
    ensure!(
        check.orientation() == image.orientation(),
        "图片方向校验未通过"
    );
    ensure!(
        mode != Mode::Lossless || image.pixels == check.pixels,
        "无损校验未通过"
    );
    let (width, height) = if image.orientation().to_exif() >= 5 {
        (image.height, image.width)
    } else {
        (image.width, image.height)
    };
    Ok(Compressed {
        bytes: out,
        width,
        height,
        method,
    })
}

fn smart(
    original_size: usize,
    quality: u8,
    fallback: u8,
    encode: impl Fn(u8) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let first = encode(quality)?;
    if first.len() < original_size {
        return Ok(first);
    }
    let smaller = encode(fallback)?;
    Ok(if smaller.len() < first.len() {
        smaller
    } else {
        first
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // TIFF EXIF with orientation 6 (90° clockwise).
    const ROTATED: &[u8] = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";

    #[test]
    fn jpeg_compression_preserves_orientation() -> Result<()> {
        let mut bytes = Vec::new();
        let mut source = JpegEncoder::new(&mut bytes, 100);
        source.add_app_segment(1, [b"Exif\0\0".as_slice(), ROTATED].concat())?;
        let pixels: Vec<_> = (0..96 * 64 * 3).map(|i| (i * 193 % 251) as u8).collect();
        source.encode(&pixels, 96, 64, jpeg_encoder::ColorType::Rgb)?;

        let result = compress(&bytes, Format::Jpeg, Mode::Smart)?;
        assert!(result.bytes.len() < bytes.len());
        assert_eq!((result.width, result.height), (64, 96));
        assert_eq!(
            Raster::decode(&result.bytes, Format::Jpeg)?.exif.as_deref(),
            Some(ROTATED)
        );
        assert!(compress(&bytes, Format::Jpeg, Mode::Lossless).is_err());
        Ok(())
    }

    #[test]
    fn webp_compression_preserves_alpha_and_lossless_pixels() -> Result<()> {
        let pixels: Vec<_> = (0..96 * 64)
            .flat_map(|i| [(i % 251) as u8, 201, 57, (i % 256) as u8])
            .collect();
        let mut bytes = Vec::new();
        let mut source = WebPEncoder::new(&mut bytes);
        source.set_exif_metadata(ROTATED.to_vec());
        source.encode(&pixels, 96, 64, image_webp::ColorType::Rgba8)?;

        for mode in [Mode::Smart, Mode::Compact, Mode::Lossless] {
            let result = compress(&bytes, Format::Webp, mode)?;
            assert_eq!((result.width, result.height), (64, 96));
            let decoded = Raster::decode(&result.bytes, Format::Webp)?;
            assert_eq!(decoded.color, ColorType::Rgba8);
            assert!(
                pixels
                    .iter()
                    .skip(3)
                    .step_by(4)
                    .eq(decoded.pixels.iter().skip(3).step_by(4))
            );
            if mode == Mode::Lossless {
                assert_eq!(decoded.pixels, pixels);
            }
        }
        Ok(())
    }
}
