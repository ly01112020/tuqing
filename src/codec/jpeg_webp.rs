use std::io::Cursor;

use anyhow::{Context, Result, bail, ensure};
use image::{
    ColorType, ImageDecoder,
    codecs::{jpeg::JpegDecoder, webp::WebPDecoder},
    metadata::Orientation,
};
use jpeg_encoder::{Encoder as JpegEncoder, SamplingFactor};
use libwebp_sys as webp;

use super::{Compressed, Format, Mode, check_dimensions};

pub(super) struct Raster {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) color: ColorType,
    pub(super) pixels: Vec<u8>,
    pub(super) icc: Option<Vec<u8>>,
    pub(super) exif: Option<Vec<u8>>,
    pub(super) xmp: Option<Vec<u8>>,
}

impl Raster {
    pub(super) fn decode(bytes: &[u8], format: Format) -> Result<Self> {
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
            Format::Png | Format::Svg => unreachable!(),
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

    pub(super) fn orientation(&self) -> Orientation {
        self.exif
            .as_deref()
            .and_then(|exif| {
                Orientation::from_exif_chunk(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))
            })
            .unwrap_or(Orientation::NoTransforms)
    }

    pub(super) fn encode_jpeg(&self, quality: u8, full_chroma: bool) -> Result<Vec<u8>> {
        ensure!(
            self.width <= 65535 && self.height <= 65535,
            "尺寸超出 JPEG 限制"
        );
        let color = match self.color {
            ColorType::L8 => jpeg_encoder::ColorType::Luma,
            ColorType::Rgb8 => jpeg_encoder::ColorType::Rgb,
            _ => bail!("暂不支持这个 JPEG 色彩格式"),
        };
        let mut out = Vec::new();
        let mut encoder = JpegEncoder::new(&mut out, quality);
        encoder.set_optimized_huffman_tables(true);
        // Avoid blending neighbouring colours on fine lines and coloured text.
        if full_chroma {
            encoder.set_sampling_factor(SamplingFactor::F_1_1);
        } else {
            encoder.set_sampling_factor(SamplingFactor::F_2_2);
        }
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
        self.webp(quality, 100, false)
    }
    pub(super) fn webp(&self, quality: Option<u8>, near: i32, deep: bool) -> Result<Vec<u8>> {
        let import: unsafe extern "C" fn(*mut webp::WebPPicture, *const u8, i32) -> i32 =
            match self.color {
                ColorType::Rgb8 => webp::WebPPictureImportRGB,
                ColorType::Rgba8 => webp::WebPPictureImportRGBA,
                _ => bail!("不支持这个 WebP 色彩格式"),
            };
        ensure!(
            self.width > 0
                && self.height > 0
                && self.width <= webp::WEBP_MAX_DIMENSION
                && self.height <= webp::WEBP_MAX_DIMENSION,
            "WebP 尺寸超出支持范围"
        );
        let stride = self.width as usize * self.color.bytes_per_pixel() as usize;
        ensure!(
            self.pixels.len() == stride * self.height as usize,
            "WebP 像素数据不完整"
        );

        let mut config = webp::WebPConfig::new()
            .ok()
            .context("无法初始化 WebP 编码参数")?;
        config.lossless = i32::from(quality.is_none());
        config.exact = 1; // Preserve RGB under fully transparent pixels in lossless mode.
        config.quality = f32::from(quality.unwrap_or(75));
        config.thread_level = i32::from(deep && self.width * self.height > 1_000_000);
        config.method = if deep
            && (self.width * self.height <= 1_000_000 || quality.is_some_and(|q| q >= 97))
        {
            6
        } else if quality.is_some() {
            4
        } else {
            5
        };
        config.near_lossless = near;
        config.use_sharp_yuv = 1;
        let mut picture = webp::WebPPicture::new()
            .ok()
            .context("无法创建 WebP 图片")?;
        picture.use_argb = 1;
        picture.width = self.width as i32;
        picture.height = self.height as i32;

        // The validated, tightly packed source and writer live until the synchronous
        // encoder returns. Free both allocations even if import or encoding fails.
        let bytes = unsafe {
            let mut writer = std::mem::MaybeUninit::uninit();
            webp::WebPMemoryWriterInit(writer.as_mut_ptr());
            let mut writer = writer.assume_init();
            picture.writer = Some(webp::WebPMemoryWrite);
            picture.custom_ptr = std::ptr::addr_of_mut!(writer).cast();
            let success = import(&mut picture, self.pixels.as_ptr(), stride as i32) != 0
                && webp::WebPEncode(&config, &mut picture) != 0;
            webp::WebPPictureFree(&mut picture);
            let encoded = (success && !writer.mem.is_null())
                .then(|| std::slice::from_raw_parts(writer.mem, writer.size).to_vec());
            webp::WebPMemoryWriterClear(&mut writer);
            encoded.context("WebP 编码失败")?
        };
        self.add_metadata(bytes)
    }

    fn add_metadata(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        use webp::{WebPData, WebPMuxError::WEBP_MUX_OK};
        let chunks = [
            (c"ICCP", &self.icc),
            (c"EXIF", &self.exif),
            (c"XMP ", &self.xmp),
        ];
        if chunks.iter().all(|(_, value)| value.is_none()) {
            return Ok(bytes);
        }
        let data = |v: &[u8]| WebPData {
            bytes: v.as_ptr(),
            size: v.len(),
        };
        // Mux borrows the freshly encoded image and metadata until assembly.
        unsafe {
            let mux = webp::WebPMuxCreateInternal(&data(&bytes), 0, webp::WebPGetMuxABIVersion());
            ensure!(!mux.is_null(), "无法创建 WebP 元数据容器");
            let mut out = WebPData::default();
            let success = chunks.into_iter().all(|(tag, value)| {
                value.as_ref().is_none_or(|v| {
                    webp::WebPMuxSetChunk(mux, tag.as_ptr(), &data(v), 0) == WEBP_MUX_OK
                })
            }) && webp::WebPMuxAssemble(mux, &mut out) == WEBP_MUX_OK;
            webp::WebPMuxDelete(mux);
            let output = (success && !out.bytes.is_null())
                .then(|| std::slice::from_raw_parts(out.bytes, out.size).to_vec());
            webp::WebPDataClear(&mut out);
            output.context("写入 WebP 元数据失败")
        }
    }
}

pub(super) fn compress(bytes: &[u8], format: Format, mode: Mode) -> Result<Compressed> {
    ensure!(
        format != Format::Jpeg || mode != Mode::Lossless,
        "JPEG 请使用智能压缩或小体积模式"
    );
    let image = Raster::decode(bytes, format)?;
    let mut exact_pixels = mode == Mode::Lossless;
    let (mut out, mut method) = match (format, mode) {
        (Format::Jpeg, Mode::Smart) => (
            smart(bytes.len(), 88, 82, |quality| {
                image.encode_jpeg(quality, quality == 88)
            })?,
            "JPEG 智能压缩",
        ),
        (Format::Jpeg, Mode::Compact) => (image.encode_jpeg(70, false)?, "JPEG 小体积"),
        (Format::Webp, Mode::Smart) => (
            smart(bytes.len(), 84, 76, |quality| {
                image.encode_webp(Some(quality))
            })?,
            "WebP 智能压缩",
        ),
        (Format::Webp, Mode::Compact) => (image.encode_webp(Some(65))?, "WebP 小体积"),
        (Format::Webp, Mode::Lossless) => (image.encode_webp(None)?, "WebP 像素无损"),
        _ => unreachable!(),
    };
    // Screenshots and icons can be smaller with an exact VP8L representation.
    if format == Format::Webp && mode != Mode::Lossless && out.len() >= bytes.len() {
        let exact = image.encode_webp(None)?;
        if exact.len() < out.len() {
            out = exact;
            method = "WebP 像素无损";
            exact_pixels = true;
        }
    }
    let check = Raster::decode(&out, format)?;
    ensure!(
        (check.width, check.height) == (image.width, image.height),
        "尺寸校验未通过"
    );
    ensure!(
        check.orientation() == image.orientation(),
        "图片方向校验未通过"
    );
    if format == Format::Webp {
        // The encoder may omit a uniformly opaque alpha channel.
        let src = image
            .pixels
            .chunks_exact(image.color.bytes_per_pixel() as usize);
        let dst = check
            .pixels
            .chunks_exact(check.color.bytes_per_pixel() as usize);
        for (a, b) in src.zip(dst) {
            ensure!(
                a.get(3).unwrap_or(&255) == b.get(3).unwrap_or(&255),
                "透明度校验未通过"
            );
            ensure!(!exact_pixels || a[..3] == b[..3], "无损校验未通过");
        }
    }
    let (width, height) = if image.orientation().to_exif() >= 5 {
        (image.height, image.width)
    } else {
        (image.width, image.height)
    };
    Ok(Compressed {
        score: None,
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
    use image_webp::WebPEncoder;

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
        let png = super::super::process(&bytes, Format::Jpeg, Mode::Lossless, Some(Format::Png))?;
        let img = super::super::decode(&png.bytes)?;
        assert_eq!((img.w, img.h), (64, 96));
        assert_eq!(
            img.pixels
                .into_iter()
                .flat_map(|p| [p.r, p.g, p.b])
                .collect::<Vec<_>>(),
            image::load_from_memory(&bytes)?
                .rotate90()
                .to_rgb8()
                .into_raw()
        );
        Ok(())
    }

    #[test]
    fn smart_jpeg_keeps_fine_chroma_detail() -> Result<()> {
        let pixels: Vec<u8> = (0..128 * 64)
            .flat_map(|i| {
                if i % 2 == 0 {
                    [205, 35, 40]
                } else {
                    [20, 110, 160]
                }
            })
            .collect();
        let mut bytes = Vec::new();
        let enc = JpegEncoder::new(&mut bytes, 100);
        enc.encode(&pixels, 128, 64, jpeg_encoder::ColorType::Rgb)?;
        let result = compress(&bytes, Format::Jpeg, Mode::Smart)?;
        let decoded = Raster::decode(&result.bytes, Format::Jpeg)?;
        for pair in decoded.pixels.chunks_exact(6) {
            assert!(pair[0].saturating_sub(pair[3]) > 120, "lost red-blue edge");
        }
        Ok(())
    }

    #[test]
    fn webp_falls_back_to_exact_encoding_for_two_colour_graphics() -> Result<()> {
        let pixels: Vec<u8> = (0..128 * 128)
            .flat_map(|i| {
                if (i % 128 * (i % 128) ^ (i / 128)) % 15 < 4 {
                    [20, 40, 130]
                } else {
                    [248, 249, 250]
                }
            })
            .collect();
        let mut bytes = Vec::new();
        WebPEncoder::new(&mut bytes).encode(&pixels, 128, 128, image_webp::ColorType::Rgb8)?;
        let result = compress(&bytes, Format::Webp, Mode::Smart)?;
        assert!(result.bytes.len() < bytes.len());
        assert_eq!(Raster::decode(&result.bytes, Format::Webp)?.pixels, pixels);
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
