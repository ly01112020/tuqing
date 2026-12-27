use anyhow::{Result, ensure};
use flate2 as _; // Use zlib-rs for the PNG encoder.
use imagequant::RGBA;
use png::{ColorType, Compression, Decoder, Encoder, FilterType, Transformations};
use std::path::Path;

mod jpeg_webp;

#[derive(Copy, Clone, PartialEq)]
pub enum Format {
    Png,
    Jpeg,
    Webp,
}

impl Format {
    pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("png") {
            Some(Self::Png)
        } else if ["jpg", "jpeg"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            Some(Self::Jpeg)
        } else if ext.eq_ignore_ascii_case("webp") {
            Some(Self::Webp)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }
}

#[derive(Copy, Clone, PartialEq)]
pub enum Mode {
    Smart,
    Compact,
    Lossless,
}

pub struct Compressed {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub method: &'static str,
}

pub fn compress(bytes: &[u8], format: Format, mode: Mode) -> Result<Compressed> {
    if format != Format::Png {
        return jpeg_webp::compress(bytes, format, mode);
    }
    let image = decode(bytes)?;
    let (bytes, method) = image.compress(bytes.len(), mode)?;
    let check = decode(&bytes)?;
    ensure!((check.w, check.h) == (image.w, image.h), "尺寸校验未通过");
    ensure!(
        mode != Mode::Lossless || image.pixels == check.pixels,
        "无损校验未通过"
    );
    Ok(Compressed {
        bytes,
        width: image.w,
        height: image.h,
        method,
    })
}

fn check_dimensions(width: u32, height: u32) -> Result<()> {
    ensure!(
        u64::from(width) * u64::from(height) <= 32_000_000,
        "图片超过 3200 万像素"
    );
    Ok(())
}

struct Picture {
    w: u32,
    h: u32,
    pixels: Vec<RGBA>,
    opaque: bool,
    info: png::Info<'static>,
}

fn decode(bytes: &[u8]) -> Result<Picture> {
    let mut dec = Decoder::new(bytes);
    dec.set_transformations(Transformations::EXPAND);
    let mut r = dec.read_info()?;
    let src = r.info();
    ensure!(src.animation_control.is_none(), "动图已跳过，避免丢帧");
    ensure!(
        src.bit_depth != png::BitDepth::Sixteen,
        "暂不处理 16 位 PNG"
    );
    check_dimensions(src.width, src.height)?;
    let mut info = png::Info::with_size(src.width, src.height);
    info.srgb = src.srgb;
    info.source_gamma = src.source_gamma;
    info.source_chromaticities = src.source_chromaticities;
    info.icc_profile = src.icc_profile.clone();
    info.exif_metadata = src.exif_metadata.clone();
    let mut buf = vec![0; r.output_buffer_size()];
    let frame = r.next_frame(&mut buf)?;
    let pixels: Vec<_> = buf[..frame.buffer_size()]
        .chunks_exact(frame.color_type.samples())
        .map(|p| match *p {
            [g] => RGBA::new(g, g, g, 255),
            [g, a] => RGBA::new(g, g, g, a),
            [r, g, b] => RGBA::new(r, g, b, 255),
            [r, g, b, a] => RGBA::new(r, g, b, a),
            _ => unreachable!(),
        })
        .collect();
    let opaque = pixels.iter().all(|p| p.a == 255);
    Ok(Picture {
        w: frame.width,
        h: frame.height,
        pixels,
        opaque,
        info,
    })
}

impl Picture {
    fn encode(&self, data: &[u8], palette: Option<&[RGBA]>) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let mut enc = Encoder::with_info(&mut bytes, self.info.clone())?;
            enc.set_compression(Compression::Default);
            if let Some(pal) = palette {
                enc.set_color(ColorType::Indexed);
                enc.set_filter(FilterType::NoFilter);
                enc.set_palette(pal.iter().flat_map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>());
                if let Some(k) = pal.iter().rposition(|p| p.a != 255) {
                    enc.set_trns(pal[..=k].iter().map(|p| p.a).collect::<Vec<_>>());
                }
            } else {
                enc.set_color(if self.opaque {
                    ColorType::Rgb
                } else {
                    ColorType::Rgba
                });
                enc.set_filter(FilterType::Paeth);
            }
            let mut writer = enc.write_header()?;
            writer.write_image_data(data)?;
            writer.finish()?;
        }
        Ok(bytes)
    }
    fn palette(&self, colors: u32, compact: bool) -> Result<Vec<u8>> {
        let mut attr = imagequant::new();
        attr.set_speed(3)?;
        if compact {
            attr.set_quality(if colors < 256 { 80 } else { 0 }, 98)?;
        } else {
            attr.set_quality(93, 100)?;
        }
        attr.set_max_colors(colors)?;
        let mut im = attr.new_image_borrowed(&self.pixels, self.w as usize, self.h as usize, 0.)?;
        let mut q = attr.quantize(&mut im)?;
        q.set_dithering_level(if compact { 0.5 } else { 0.75 })?;
        let (pal, idx) = q.remapped(&mut im)?;
        self.encode(&idx, Some(&pal))
    }
    // Quantize residuals against the same reconstructed neighbours as the PNG Paeth filter.
    // The error bound applies per sample, so it cannot accumulate across the scanline.
    fn predict(&self, tol: i32, adjust_alpha: bool) -> Result<Vec<u8>> {
        let n = if self.opaque { 3 } else { 4 };
        let stride = self.w as usize * n;
        let mut data: Vec<u8> = Vec::with_capacity(n * self.pixels.len());
        for p in &self.pixels {
            for (ch, &v) in [p.r, p.g, p.b, p.a][..n].iter().enumerate() {
                let i = data.len();
                if (ch == 3 && !adjust_alpha) || v == 0 || v == 255 || tol == 0 {
                    data.push(v);
                    continue;
                }
                let left = i % stride >= n;
                let a = if left { data[i - n] as i32 } else { 0 };
                let b = if i >= stride {
                    data[i - stride] as i32
                } else {
                    0
                };
                let c = if left && i >= stride {
                    data[i - stride - n] as i32
                } else {
                    0
                };
                let da = (b - c).abs();
                let db = (a - c).abs();
                let dc = (a + b - 2 * c).abs();
                let pred = if da <= db && da <= dc {
                    a
                } else if db <= dc {
                    b
                } else {
                    c
                };
                let delta = v as i32 - pred;
                let tol = if ch == 3 {
                    1
                } else if adjust_alpha && p.a < 150 {
                    6
                } else {
                    tol
                };
                let step = 2 * tol + 1;
                let rounded = (delta.abs() + tol) / step * step;
                data.push((pred + delta.signum() * rounded).clamp(0, 255) as u8);
            }
        }
        self.encode(&data, None)
    }
}

impl Picture {
    fn compress(&self, size: usize, mode: Mode) -> Result<(Vec<u8>, &'static str)> {
        if mode == Mode::Compact {
            return Ok((
                self.palette(176, true)
                    .or_else(|_| self.palette(256, true))?,
                "小体积调色板",
            ));
        }
        if mode == Mode::Lossless {
            return Ok((self.predict(0, false)?, "像素无损"));
        }
        let target = size * 2 / 5;
        let mut best = (self.predict(1, false)?, "精细压缩");
        if best.0.len() <= target {
            return Ok(best);
        }
        if let Ok(indexed) = self.palette(256, false) {
            if indexed.len() < best.0.len() {
                best = (indexed, "智能调色板");
            }
            if best.0.len() <= target {
                return Ok(best);
            }
            if let Ok(smaller) = self.palette(224, false)
                && smaller.len() < best.0.len()
            {
                best = (smaller, "智能调色板");
            }
        }
        for (error, adjust_alpha) in [(2, false), (3, false), (4, true)] {
            if best.0.len() <= target || (adjust_alpha && self.opaque) {
                break;
            }
            let out = self.predict(error, adjust_alpha)?;
            if out.len() < best.0.len() {
                best = (
                    out,
                    if adjust_alpha {
                        "透明度优化"
                    } else {
                        "真彩压缩"
                    },
                );
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Picture {
        let pixels = (0..4096u32)
            .map(|i| RGBA::new((i / 16) as u8, (i % 256) as u8, 205, (i % 64 * 4) as u8))
            .collect();
        Picture {
            w: 64,
            h: 64,
            info: png::Info::with_size(64, 64),
            opaque: false,
            pixels,
        }
    }
    #[test]
    fn exact_rgba_roundtrip() {
        let src = fixture();
        let data = src.compress(99999, Mode::Lossless).unwrap().0;
        assert_eq!(decode(&data).unwrap().pixels, src.pixels);
    }
    #[test]
    fn error_bound_and_alpha() {
        let src = fixture();
        for (t, alpha) in [(1, false), (2, false), (3, false), (4, true)] {
            let dst = decode(&src.predict(t, alpha).unwrap()).unwrap();
            for (p, q) in src.pixels.iter().zip(dst.pixels) {
                let bound = if alpha && p.a < 150 { 6 } else { t as u8 };
                assert!(p.a.abs_diff(q.a) <= u8::from(alpha));
                assert!(
                    p.r.abs_diff(q.r) <= bound
                        && p.g.abs_diff(q.g) <= bound
                        && p.b.abs_diff(q.b) <= bound
                );
            }
        }
    }
    #[test]
    fn compact_preserves_dimensions_and_transparency() {
        let data = fixture().compress(99999, Mode::Compact).unwrap().0;
        let img = decode(&data).unwrap();
        assert_eq!((img.w, img.h, img.opaque), (64, 64, false));
    }
    #[test]
    fn rejects_invalid_data() {
        assert!(decode(b"broken").is_err());
    }
}
