//! Prepare a straight-alpha text bitmap for the YUV420 compositor.
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, ensure};
use ffmpeg_next::{
    frame,
    util::{
        color::{Range, Space},
        format::pixel::Pixel,
    },
};
use rayon::prelude::*;

use crate::{
    animation::{TextPlayback, TextPreparation},
    bitmap::StraightRgbaBitmap,
    ffmpeg::execution,
    preparation::ResourceBudget,
    style::TextStyle,
    text::rasterize_overlay_text_bounded,
};

use super::overlay::{OverlayFrame, alpha_bounds, chroma_alpha, prepare_execution};

pub struct TextOverlay {
    overlay: Arc<OverlayFrame>,
    playback: TextPlayback,
}

impl TextOverlay {
    pub fn prepare(
        style: &TextStyle,
        text: &str,
        context: TextPreparation,
    ) -> Result<Option<Self>> {
        Self::prepare_budgeted(style, text, context, None)
    }

    pub fn prepare_budgeted(
        style: &TextStyle,
        text: &str,
        context: TextPreparation,
        budget: Option<&ResourceBudget>,
    ) -> Result<Option<Self>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let bitmap = rasterize_overlay_text_bounded(
            style,
            text,
            context.canvas_width,
            context.canvas_height,
            budget,
        )?;
        let playback = TextPlayback::new(style, context, (bitmap.width, bitmap.height));
        let _workspace = budget
            .map(|budget| budget.reserve(bitmap.pixels.len()))
            .transpose()?;
        let prepared_bytes =
            (bitmap.width as usize).div_ceil(128) * 128 * bitmap.height as usize * 3;
        let lease = budget
            .map(|budget| budget.reserve(prepared_bytes))
            .transpose()?;
        let prepared = rgba_to_yuva420p(&bitmap).context("failed to create text overlay frame")?;
        let alpha = chroma_alpha(&prepared, bitmap.width, bitmap.height);
        let bounds = alpha_bounds(&prepared);
        if style.opacity > 0.0 {
            prepare_execution(bounds);
        }

        Ok(Some(Self {
            overlay: Arc::new(OverlayFrame {
                lease,
                bounds,
                frame: prepared,
                chroma_alpha: alpha,
                x: 0,
                y: 0,
                width: bitmap.width,
                height: bitmap.height,
                opacity: (style.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            }),
            playback,
        }))
    }

    pub fn snapshot(&self, program_frame: i64, scroll_frame: i64) -> Option<TextFrame> {
        let placement = self.playback.evaluate(program_frame, scroll_frame);
        (placement.opacity > 0.0).then(|| TextFrame {
            surface: self.overlay.clone(),
            x: even_signed(placement.x),
            y: even_signed(placement.y),
            offset: (0.0, 0.0),
            scale: 1.0,
            opacity: placement.opacity,
            clip: None,
        })
    }

    pub fn blend(&mut self, target: &mut frame::Video, program_frame: i64, scroll_frame: i64) {
        if let Some(snapshot) = self.snapshot(program_frame, scroll_frame) {
            snapshot.blend(target);
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.overlay.width, self.overlay.height)
    }
}

pub use super::surface::{SurfaceFrame as TextFrame, SurfaceScaleCache as TextScaleCache};

pub type TextOverlays = [Option<TextFrame>; 2];

pub(super) fn rgba_to_yuva420p(bitmap: &StraightRgbaBitmap) -> Result<frame::Video> {
    let rgba = &bitmap.pixels;
    let (width, height) = (bitmap.width, bitmap.height);
    let mut frame = frame::Video::new(Pixel::YUVA420P, width, height);
    frame.set_color_space(Space::SMPTE170M);
    frame.set_color_range(Range::MPEG);
    let width = width as usize;
    let height = height as usize;

    let y_stride = frame.stride(0);
    let u_stride = frame.stride(1);
    let v_stride = frame.stride(2);
    let a_stride = frame.stride(3);

    for y in 0..height {
        for x in 0..width {
            let src_idx = (y * width + x) * 4;
            let (yy, _, _) = rgb_to_yuv(rgba[src_idx], rgba[src_idx + 1], rgba[src_idx + 2]);
            frame.data_mut(0)[y * y_stride + x] = yy;
            frame.data_mut(3)[y * a_stride + x] = rgba[src_idx + 3];
        }
    }

    for y in 0..height / 2 {
        for x in 0..width / 2 {
            let mut r = 0_u32;
            let mut g = 0_u32;
            let mut b = 0_u32;
            let mut coverage = 0_u32;

            for dy in 0..2 {
                for dx in 0..2 {
                    let px = x * 2 + dx;
                    let py = y * 2 + dy;
                    let src_idx = (py * width + px) * 4;
                    let alpha = u32::from(rgba[src_idx + 3]);
                    r += u32::from(rgba[src_idx]) * alpha;
                    g += u32::from(rgba[src_idx + 1]) * alpha;
                    b += u32::from(rgba[src_idx + 2]) * alpha;
                    coverage += alpha;
                }
            }

            // Reduce color by coverage before subsampling alpha separately.
            // Transparent RGB must not dilute visible edge colors.
            let rgb = if coverage == 0 {
                [0; 3]
            } else {
                [r, g, b].map(|value| ((value + coverage / 2) / coverage) as u8)
            };
            let (_, u, v) = rgb_to_yuv(rgb[0], rgb[1], rgb[2]);
            frame.data_mut(1)[y * u_stride + x] = u;
            frame.data_mut(2)[y * v_stride + x] = v;
        }
    }

    Ok(frame)
}

static UNPREMULTIPLY: OnceLock<[[u8; 256]; 256]> = OnceLock::new();
static LUMA: OnceLock<([u16; 256], [u16; 256], [u16; 256])> = OnceLock::new();

fn luma_tables() -> (
    &'static [u16; 256],
    &'static [u16; 256],
    &'static [u16; 256],
) {
    let tables = LUMA.get_or_init(|| {
        let mut red = [0_u16; 256];
        let mut green = [0_u16; 256];
        let mut blue = [0_u16; 256];
        for value in 0..=255_u16 {
            red[value as usize] = 66 * value;
            green[value as usize] = 129 * value;
            blue[value as usize] = 25 * value;
        }
        (red, green, blue)
    });

    (&tables.0, &tables.1, &tables.2)
}

pub(super) fn unpremultiply(alpha: u8, value: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == 255 {
        return value;
    }

    UNPREMULTIPLY.get_or_init(|| {
        let mut table = [[0_u8; 256]; 256];
        for alpha in 1_u16..=255 {
            for value in 0_u16..=255 {
                table[alpha as usize][value as usize] =
                    ((value * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
        table
    })[alpha as usize][value as usize]
}

/// Convert a premultiplied BGRA rectangle straight into YUVA420P. Cropping and
/// chroma coverage are handled while reading the source, avoiding an
/// intermediate straight RGBA bitmap and one division per color channel.
pub(super) fn bgra_to_yuva420p(
    bgra: &[u8],
    source_width: u32,
    source_height: u32,
    region: (u32, u32, u32, u32),
) -> Result<frame::Video> {
    let (x, y, width, height) = region;
    ensure!(
        width >= 2 && height >= 2 && width.is_multiple_of(2) && height.is_multiple_of(2),
        "YUVA420P region must be even and at least 2x2"
    );
    ensure!(
        u64::from(x) + u64::from(width) <= u64::from(source_width)
            && u64::from(y) + u64::from(height) <= u64::from(source_height),
        "YUVA420P region exceeds its source"
    );
    ensure!(
        bgra.len() == source_width as usize * source_height as usize * 4,
        "BGRA source has {} bytes, expected {}",
        bgra.len(),
        source_width as usize * source_height as usize * 4
    );

    let mut frame = frame::Video::new(Pixel::YUVA420P, width, height);
    frame.set_color_space(Space::SMPTE170M);
    frame.set_color_range(Range::MPEG);

    let (width, height) = (width as usize, height as usize);
    let source_stride = source_width as usize * 4;
    let (x, y) = (x as usize, y as usize);
    let y_stride = frame.stride(0);
    let u_stride = frame.stride(1);
    let v_stride = frame.stride(2);
    let alpha_stride = frame.stride(3);
    let (luma_r, luma_g, luma_b) = luma_tables();
    let shared_pool = execution::try_shared();

    let fill_luma = |row: usize, target: &mut [u8]| {
        let source_row = (y + row) * source_stride + x * 4;
        for (column, pixel) in target[..width].iter_mut().enumerate() {
            let source = source_row + column * 4;
            let alpha = bgra[source + 3];
            let (red, green, blue) = if alpha == 255 {
                (bgra[source + 2], bgra[source + 1], bgra[source])
            } else {
                (
                    unpremultiply(alpha, bgra[source + 2]),
                    unpremultiply(alpha, bgra[source + 1]),
                    unpremultiply(alpha, bgra[source]),
                )
            };
            *pixel = ((luma_r[red as usize] + luma_g[green as usize] + luma_b[blue as usize] + 128)
                >> 8) as u8
                + 16;
        }
    };

    let y_plane = frame.data_mut(0);
    if let Some(shared) = shared_pool.as_ref() {
        shared.pool.install(|| {
            y_plane
                .par_chunks_mut(y_stride)
                .enumerate()
                .take(height)
                .for_each(|(row, target)| fill_luma(row, target));
        });
    } else {
        for (row, target) in y_plane.chunks_mut(y_stride).enumerate().take(height) {
            fill_luma(row, target);
        }
    }

    let fill_alpha = |row: usize, target: &mut [u8]| {
        let source_row = (y + row) * source_stride + x * 4 + 3;
        for (column, pixel) in target[..width].iter_mut().enumerate() {
            *pixel = bgra[source_row + column * 4];
        }
    };

    let alpha_plane = frame.data_mut(3);
    if let Some(shared) = shared_pool.as_ref() {
        shared.pool.install(|| {
            alpha_plane
                .par_chunks_mut(alpha_stride)
                .enumerate()
                .take(height)
                .for_each(|(row, target)| fill_alpha(row, target));
        });
    } else {
        for (row, target) in alpha_plane
            .chunks_mut(alpha_stride)
            .enumerate()
            .take(height)
        {
            fill_alpha(row, target);
        }
    }

    let chroma_width = width / 2;
    let chroma_height = height / 2;
    let mut u_values = vec![0_u8; chroma_width * chroma_height];
    let mut v_values = vec![0_u8; chroma_width * chroma_height];

    let fill_chroma = |row: usize, u_row: &mut [u8], v_row: &mut [u8]| {
        for column in 0..chroma_width {
            let mut red = 0_u32;
            let mut green = 0_u32;
            let mut blue = 0_u32;
            let mut coverage = 0_u32;

            for dy in 0..2 {
                for dx in 0..2 {
                    let source = (y + row * 2 + dy) * source_stride + (x + column * 2 + dx) * 4;
                    coverage += u32::from(bgra[source + 3]);
                    blue += u32::from(bgra[source]);
                    green += u32::from(bgra[source + 1]);
                    red += u32::from(bgra[source + 2]);
                }
            }

            let rgb = if coverage == 0 {
                [0; 3]
            } else {
                [red, green, blue]
                    .map(|value| ((value * 255 + coverage / 2) / coverage).min(255) as u8)
            };
            let (_, u, v) = rgb_to_yuv(rgb[0], rgb[1], rgb[2]);
            u_row[column] = u;
            v_row[column] = v;
        }
    };

    if let Some(shared) = shared_pool.as_ref() {
        shared.pool.install(|| {
            u_values
                .par_chunks_mut(chroma_width)
                .zip(v_values.par_chunks_mut(chroma_width))
                .enumerate()
                .for_each(|(row, (u_row, v_row))| fill_chroma(row, u_row, v_row));
        });
    } else {
        for (row, (u_row, v_row)) in u_values
            .chunks_mut(chroma_width)
            .zip(v_values.chunks_mut(chroma_width))
            .enumerate()
        {
            fill_chroma(row, u_row, v_row);
        }
    }

    let u_plane = frame.data_mut(1);
    for row in 0..chroma_height {
        u_plane[row * u_stride..row * u_stride + chroma_width]
            .copy_from_slice(&u_values[row * chroma_width..(row + 1) * chroma_width]);
    }

    let v_plane = frame.data_mut(2);
    for row in 0..chroma_height {
        v_plane[row * v_stride..row * v_stride + chroma_width]
            .copy_from_slice(&v_values[row * chroma_width..(row + 1) * chroma_width]);
    }

    Ok(frame)
}

fn rgb_to_yuv(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let r = i32::from(r);
    let g = i32::from(g);
    let b = i32::from(b);
    let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (clamp_u8(y), clamp_u8(u), clamp_u8(v))
}

fn clamp_u8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

fn even_signed(value: i32) -> i32 {
    value & !1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::TextTiming,
        style::{RgbaColor, TextPosition},
    };

    #[test]
    fn text_preparation_applies_white_coverage_only_once() {
        let style = TextStyle {
            text_color: RgbaColor {
                r: 255,
                g: 255,
                b: 255,
                a: 128,
            },
            position_x: TextPosition::Pixels(0),
            position_y: TextPosition::Pixels(0),
            ..TextStyle::default()
        };
        let context = TextPreparation {
            canvas_width: 320,
            canvas_height: 100,
            frames_per_second: 25,
            timing: TextTiming::default(),
        };
        let mut overlay = TextOverlay::prepare(&style, "MMMM", context)
            .unwrap()
            .unwrap();
        let mut target = frame::Video::new(Pixel::YUV420P, 320, 100);
        for plane in 0..3 {
            target
                .data_mut(plane)
                .fill(if plane == 0 { 16 } else { 128 });
        }
        overlay.blend(&mut target, 0, 0);
        // Limited-range white at 50% coverage over black is Y=126, not Y=71.
        assert_eq!(target.data(0).iter().copied().max(), Some(126));
    }

    #[test]
    fn transparent_neighbors_do_not_dilute_chroma() {
        let bitmap = StraightRgbaBitmap {
            width: 2,
            height: 2,
            pixels: vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0],
        };
        let prepared = rgba_to_yuva420p(&bitmap).unwrap();
        let (_, u, v) = rgb_to_yuv(255, 0, 0);
        assert_eq!(prepared.data(1)[0], u);
        assert_eq!(prepared.data(2)[0], v);
        assert_eq!(chroma_alpha(&prepared, 2, 2), vec![63]);
    }

    #[test]
    fn unpremultiply_table_handles_edge_alphas() {
        assert_eq!(unpremultiply(0, 200), 0);
        assert_eq!(unpremultiply(255, 77), 77);
        assert_eq!(unpremultiply(128, 128), 255);
        assert_eq!(unpremultiply(64, 32), 128);
    }

    #[test]
    fn bgra_to_yuva420p_converts_a_cropped_region() {
        let mut bgra = vec![0_u8; 4 * 4 * 4];
        let (row, column) = (1_usize, 1_usize);
        let offset = (row * 4 + column) * 4;
        bgra[offset..offset + 4].copy_from_slice(&[0, 0, 255, 255]);

        let prepared = bgra_to_yuva420p(&bgra, 4, 4, (1, 1, 2, 2)).unwrap();
        let (luma, u, v) = rgb_to_yuv(255, 0, 0);

        assert_eq!((prepared.width(), prepared.height()), (2, 2));
        assert_eq!(prepared.data(0)[0], luma);
        assert_eq!(prepared.data(3)[0], 255);
        assert_eq!(prepared.data(1)[0], u);
        assert_eq!(prepared.data(2)[0], v);
        assert_eq!(prepared.data(3)[1..4], [0, 0, 0]);
    }

    #[test]
    fn premultiplied_bgra_keeps_chroma_at_partial_alpha() {
        let mut bgra = vec![0_u8; 4 * 4 * 4];
        for row in 0..2 {
            for column in 0..2 {
                let offset = (row * 4 + column) * 4;
                bgra[offset..offset + 4].copy_from_slice(&[0, 0, 128, 128]);
            }
        }

        let prepared = bgra_to_yuva420p(&bgra, 4, 4, (0, 0, 2, 2)).unwrap();
        let (luma, u, v) = rgb_to_yuv(255, 0, 0);

        assert_eq!(prepared.data(0)[0], luma);
        assert_eq!(prepared.data(1)[0], u);
        assert_eq!(prepared.data(2)[0], v);
        assert_eq!(prepared.data(3)[0], 128);
    }
}
