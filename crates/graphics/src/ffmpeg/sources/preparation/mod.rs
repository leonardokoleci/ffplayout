//! Source-side alpha normalization. Runs on preparation workers, not the compositor.
use anyhow::{Result, ensure};
use ffmpeg_next::{frame, util::format::pixel::Pixel};
use rayon::ThreadPool;

#[cfg(ff_graphics_av_alpha_mode)]
use ffmpeg_next::{ffi, ffi::AVAlphaMode, util::color::TransferCharacteristic};

mod color;
mod kernels;
mod resize;
mod rgb;
mod rgba;
mod scaler;

use crate::{ffmpeg::execution, surface::Alpha};

use self::{
    color::ColorConversion,
    resize::RgbaResizer,
    rgba::{associate, attach_alpha, crop_rgba64, to_yuva},
    scaler::Scaler,
};

/// Source-relative crop rectangle in pixels: x, y, width, height. It is applied
/// in the RGBA conversion domain, before the surface is scaled to its size.
pub type Crop = (u32, u32, u32, u32);

/// Per-source resampling kernel. `Fast` preserves the legacy straight-alpha
/// standard path; the remaining variants select the actual filter kernel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScaleFilter {
    /// Fast bilinear scaling that filters color and alpha independently.
    Fast,
    /// Antialiased bilinear scaling with alpha-aware filtering.
    #[default]
    Bilinear,
    /// Bicubic (Catmull-Rom) scaling for sharper edges.
    Bicubic,
    /// Lanczos scaling for the sharpest result at the highest cost.
    Lanczos,
    /// Nearest-neighbor scaling, useful for pixel art.
    Nearest,
}

impl ScaleFilter {
    /// Map the legacy high-quality switch onto the closest filter choice.
    pub fn from_quality(high_quality: bool) -> Self {
        if high_quality {
            Self::Bilinear
        } else {
            Self::Fast
        }
    }
}

/// The cached CPU adapter accepts encoded premultiplication. The scene-level
/// alpha enum remains independent of this backend and its SDR conversion policy.
#[derive(Default)]
pub struct SourcePreparation {
    direct: Scaler,
    rgb: Scaler,
    mask: Scaler,
    resize: Scaler,
    optimized: RgbaResizer,
}

/// Explicit reference mode is for regression tests and performance comparisons.
#[derive(Clone, Copy, Default)]
pub enum PreparationExecution<'a> {
    Reference,
    /// Fast straight-alpha scaling. Premultiplied normalization is unaffected.
    Standard,
    Serial,
    Parallel(&'a ThreadPool),
    #[default]
    Adaptive,
}

impl SourcePreparation {
    pub fn prepare(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
    ) -> Result<frame::Video> {
        self.prepare_with_execution(
            source,
            auxiliary,
            alpha,
            size,
            PreparationExecution::Adaptive,
        )
    }

    /// Standard scaling may filter straight color and alpha independently, but
    /// encoded-premultiplied input is always normalized correctly.
    pub fn prepare_with_quality(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        high_quality: bool,
    ) -> Result<frame::Video> {
        self.prepare_with_filter(
            source,
            auxiliary,
            alpha,
            size,
            ScaleFilter::from_quality(high_quality),
        )
    }

    /// Prepare with the requested per-source scaling filter.
    pub fn prepare_with_filter(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        filter: ScaleFilter,
    ) -> Result<frame::Video> {
        let execution = filter_execution(filter, alpha);

        self.prepare_cropped_with_execution_and_filter(
            source, auxiliary, alpha, size, execution, None, filter,
        )
    }

    pub fn prepare_with_execution(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        execution: PreparationExecution<'_>,
    ) -> Result<frame::Video> {
        self.prepare_cropped_with_execution_and_filter(
            source,
            auxiliary,
            alpha,
            size,
            execution,
            None,
            ScaleFilter::default(),
        )
    }

    /// Prepare with a source-relative crop rectangle applied before scaling.
    pub fn prepare_cropped(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        crop: Crop,
    ) -> Result<frame::Video> {
        self.prepare_cropped_with_filter(
            source,
            auxiliary,
            alpha,
            size,
            crop,
            ScaleFilter::default(),
        )
    }

    /// Prepare with a source-relative crop and the requested scaling filter.
    pub fn prepare_cropped_with_filter(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        crop: Crop,
        filter: ScaleFilter,
    ) -> Result<frame::Video> {
        let execution = filter_execution(filter, alpha);

        self.prepare_cropped_with_execution_and_filter(
            source,
            auxiliary,
            alpha,
            size,
            execution,
            Some(crop),
            filter,
        )
    }

    pub fn prepare_cropped_with_execution(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        execution: PreparationExecution<'_>,
        crop: Option<Crop>,
    ) -> Result<frame::Video> {
        self.prepare_cropped_with_execution_and_filter(
            source,
            auxiliary,
            alpha,
            size,
            execution,
            crop,
            ScaleFilter::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_cropped_with_execution_and_filter(
        &mut self,
        source: &frame::Video,
        auxiliary: Option<&frame::Video>,
        alpha: Alpha,
        size: (u32, u32),
        execution: PreparationExecution<'_>,
        crop: Option<Crop>,
        filter: ScaleFilter,
    ) -> Result<frame::Video> {
        let reference =
            matches!(execution, PreparationExecution::Reference) || cfg!(target_endian = "big");
        ensure!(
            size.0 > 0
                && size.1 > 0
                && size.0 <= 8192
                && size.1 <= 8192
                && size.0.is_multiple_of(2)
                && size.1.is_multiple_of(2),
            "invalid graphics preparation size"
        );
        ensure!(
            source.width() > 0
                && source.height() > 0
                && source.width() <= 8192
                && source.height() <= 8192,
            "invalid graphics source dimensions"
        );
        if let Some((x, y, width, height)) = crop {
            ensure!(
                width >= 2
                    && height >= 2
                    && width <= 8192
                    && height <= 8192
                    && width.is_multiple_of(2)
                    && height.is_multiple_of(2),
                "invalid graphics crop dimensions"
            );
            ensure!(
                u64::from(x) + u64::from(width) <= u64::from(source.width())
                    && u64::from(y) + u64::from(height) <= u64::from(source.height()),
                "graphics crop exceeds the source dimensions"
            );
        }
        let cropped_dimensions = crop.map_or(
            (source.width(), source.height()),
            |(_, _, width, height)| (width, height),
        );
        if let Some(mask) = auxiliary {
            ensure!(
                mask.width() == source.width() && mask.height() == source.height(),
                "graphics alpha dimensions do not match color"
            );
            ensure!(
                mask.format()
                    .descriptor()
                    .is_some_and(|format| format.nb_components() == 1),
                "graphics alpha image must be monochrome"
            );
        }

        self.optimized.reset_geometry(cropped_dimensions, size);
        let resize = size != cropped_dimensions;
        let has_alpha = auxiliary.is_some() || color::has_alpha(source);
        let cropped = crop.is_some();

        if !cropped
            && alpha == Alpha::Straight
            && (!resize || !has_alpha || matches!(execution, PreparationExecution::Standard))
        {
            let mut output = self
                .direct
                .run(source, Pixel::YUVA420P, size, None, filter)?;

            if let Some(mask) = auxiliary {
                let mask = self.mask.run(mask, Pixel::GRAY8, size, None, filter)?;
                rgba::attach_alpha8(&mask, &mut output);
            }

            mark_straight(&mut output);

            return Ok(output);
        }

        ensure!(
            alpha != Alpha::PremultipliedLinear,
            "linear-premultiplied graphics require a linear color preparation policy"
        );
        let source_pixels = u64::from(cropped_dimensions.0) * u64::from(cropped_dimensions.1);
        let target_pixels = u64::from(size.0) * u64::from(size.1);
        ensure!(
            source_pixels * 10
                + target_pixels * 12
                + if resize && !reference {
                    // Serial and four band workspaces may both be cached.
                    u64::from(size.0) * (u64::from(source.height()) + 8) * 16 + 1024 * 1024
                } else {
                    0
                }
                + crop.map_or(0, |(_, _, width, height)| {
                    u64::from(width) * u64::from(height) * 16
                })
                <= 256 * 1024 * 1024,
            "alpha preparation workspace exceeds 256 MiB; reduce source size"
        );
        let conversion = ColorConversion::from_frame(source)?;
        // An already-associated RGB16 decoder result is read-only here. Borrow
        // its pixels rather than copying a full frame through a no-op scaler.
        let mut rgb = if !reference
            && source.format() == Pixel::RGBA64LE
            && alpha == Alpha::PremultipliedEncoded
            && auxiliary.is_none()
        {
            crate::ffmpeg::reference_video_frame(source)?
        } else if !reference && let Some(rgb) = rgb::convert(source) {
            rgb
        } else {
            self.rgb.run(
                source,
                Pixel::RGBA64LE,
                (source.width(), source.height()),
                Some(conversion),
                // A same-size conversion never resamples; keep the cached
                // context stable regardless of the requested filter.
                ScaleFilter::default(),
            )?
        };

        if let Some(mask) = auxiliary {
            let mask = self.mask.run(
                mask,
                Pixel::GRAY16LE,
                (source.width(), source.height()),
                None,
                ScaleFilter::default(),
            )?;
            attach_alpha(&mask, &mut rgb);
        }

        if let Some((x, y, width, height)) = crop {
            rgb = crop_rgba64(&rgb, x, y, width, height)?;
        }

        let permit = if matches!(execution, PreparationExecution::Adaptive)
            && source_pixels.max(target_pixels) >= 3_500_000
        {
            execution::try_shared()
        } else {
            None
        };
        let pool = match execution {
            PreparationExecution::Parallel(pool) => Some(pool),
            PreparationExecution::Adaptive => permit.as_ref().map(|permit| permit.pool),
            _ => None,
        };

        if resize {
            if alpha == Alpha::Straight {
                if reference {
                    associate(&mut rgb);
                } else {
                    self.optimized.associate(&mut rgb, pool)?;
                }
            }

            rgb = if reference {
                self.resize.run(&rgb, Pixel::RGBA64LE, size, None, filter)?
            } else {
                self.optimized.run(&rgb, size, pool, filter)?
            };
        }

        let mut output = if reference {
            rgba::to_yuva_reference(&rgb, source, conversion)?
        } else {
            to_yuva(&rgb, source, conversion, pool)?
        };
        mark_straight(&mut output);

        Ok(output)
    }
}

/// The legacy fast path only differs for straight-alpha sources: it scales
/// color and alpha independently through the validated direct path.
fn filter_execution(filter: ScaleFilter, alpha: Alpha) -> PreparationExecution<'static> {
    if filter == ScaleFilter::Fast && alpha == Alpha::Straight {
        PreparationExecution::Standard
    } else {
        PreparationExecution::Adaptive
    }
}

fn mark_straight(frame: &mut frame::Video) {
    #[cfg(ff_graphics_av_alpha_mode)]
    // SAFETY: frame is exclusively borrowed and the build checked this field.
    unsafe {
        (*frame.as_mut_ptr()).alpha_mode = ffi::AVAlphaMode::AVALPHA_MODE_STRAIGHT;
    }

    #[cfg(not(ff_graphics_av_alpha_mode))]
    let _ = frame;
}

/// Decoder output is authoritative: a decoder may already have unassociated
/// a premultiplied source. Stream metadata is only a fallback for unset frames.
pub(super) fn frame_alpha(frame: &frame::Video) -> Option<Alpha> {
    #[cfg(ff_graphics_av_alpha_mode)]
    {
        // SAFETY: the frame owns this AVFrame and the build checked the header.
        let mode = unsafe { (*frame.as_ptr()).alpha_mode };

        alpha_mode(mode, frame.color_transfer_characteristic())
    }

    #[cfg(not(ff_graphics_av_alpha_mode))]
    {
        let _ = frame;

        None
    }
}

pub(super) fn stream_alpha(stream: &ffmpeg_next::format::stream::Stream<'_>) -> Option<Alpha> {
    #[cfg(ff_graphics_av_alpha_mode)]
    {
        let parameters = stream.parameters();
        // SAFETY: parameters keeps the referenced AVCodecParameters alive.
        let (mode, transfer) = unsafe {
            (
                (*parameters.as_ptr()).alpha_mode,
                (*parameters.as_ptr()).color_trc,
            )
        };

        alpha_mode(mode, transfer.into())
    }

    #[cfg(not(ff_graphics_av_alpha_mode))]
    {
        let _ = stream;

        None
    }
}

#[cfg(ff_graphics_av_alpha_mode)]
fn alpha_mode(mode: AVAlphaMode, transfer: TransferCharacteristic) -> Option<Alpha> {
    match mode {
        AVAlphaMode::AVALPHA_MODE_PREMULTIPLIED if transfer == TransferCharacteristic::Linear => {
            Some(Alpha::PremultipliedLinear)
        }
        AVAlphaMode::AVALPHA_MODE_PREMULTIPLIED => Some(Alpha::PremultipliedEncoded),
        AVAlphaMode::AVALPHA_MODE_STRAIGHT => Some(Alpha::Straight),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
