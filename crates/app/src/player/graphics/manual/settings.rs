use std::path::Path;

use anyhow::{Result, anyhow, ensure};
use ff_graphics::playback::Transition;
use serde_json::Value;

use crate::file::norm_abs_path;

use super::super::{GraphicAction, GraphicEvent, animation_track, microseconds};

/// Validate saved definitions without opening media or starting decoder workers.
pub(super) fn validate(settings: &Value, root: &Path) -> Result<()> {
    ensure!(
        settings.to_string().len() <= 64 * 1024,
        "Graphic settings are too large"
    );
    let parsed: GraphicEvent = serde_json::from_value(settings.clone())?;
    let GraphicAction::Take {
        layer,
        source,
        text,
        size,
        crop,
        opacity,
        fade_in,
        hold,
        duration,
        fade_out,
        animation,
        ..
    } = parsed.action
    else {
        anyhow::bail!("A saved graphic must contain a Take definition");
    };
    ensure!(layer <= 9_007_199_254_740_991, "Invalid layer ID");
    let lowered = source.to_ascii_lowercase();
    if lowered.starts_with("text://") {
        ensure!(
            text.is_some(),
            "A text graphic source requires text settings"
        );
        let text = text.unwrap();
        // Empty text is allowed: rule takes and use-filename layers fill the
        // content at runtime; preparation rejects a still-empty rasterization.
        ensure!(
            text.font_size > 0.0 && text.font_size.is_finite(),
            "Invalid text font size"
        );
        ensure!(
            text.line_spacing.is_finite() && text.line_spacing >= 0.0,
            "Invalid text line spacing"
        );
        ensure!(
            text.text_opacity.is_finite() && (0.0..=1.0).contains(&text.text_opacity),
            "Invalid text opacity"
        );
        if let Some(background) = &text.background {
            ensure!(
                background.opacity.is_finite() && (0.0..=1.0).contains(&background.opacity),
                "Invalid text background opacity"
            );
        }
        if let Some(scroll) = &text.scroll {
            ensure!(
                matches!(
                    scroll.direction.as_str(),
                    "none" | "left_to_right" | "right_to_left" | "up" | "down"
                ),
                "Invalid text scroll direction"
            );
            ensure!(scroll.speed > 0, "Invalid text scroll speed");
        }
    } else if source.contains("://") {
        // A remote source is always rendered as a live HTML page.
        ensure!(
            lowered.starts_with("http://") || lowered.starts_with("https://"),
            "Remote graphic sources must use http or https"
        );
    } else {
        ensure!(!source.trim().is_empty(), "A graphic source is required");
        norm_abs_path(root, &source).map_err(|error| anyhow!(error.to_string()))?;
    }
    ensure!(
        opacity.is_finite() && (0.0..=1.0).contains(&opacity),
        "Invalid opacity"
    );
    ensure!(
        duration.is_none() || hold.is_none(),
        "Use duration or hold, not both"
    );

    if let Some((width, height)) = size {
        ensure!(
            (2..=8192).contains(&width)
                && (2..=8192).contains(&height)
                && width.is_multiple_of(2)
                && height.is_multiple_of(2),
            "Graphic size must be even and within 2..8192"
        );
    }
    if let Some((_, _, width, height)) = crop {
        ensure!(
            (2..=8192).contains(&width)
                && (2..=8192).contains(&height)
                && width.is_multiple_of(2)
                && height.is_multiple_of(2),
            "Graphic crop must be even and within 2..8192"
        );
    }

    let mut transition = Transition {
        fade_in_us: microseconds(fade_in)? as u64,
        hold_us: hold
            .map(microseconds)
            .transpose()?
            .map(|value| value as u64),
        fade_out_us: microseconds(fade_out)? as u64,
    };

    if let Some(duration) = duration {
        transition = transition.within(microseconds(duration)? as u64);
    }

    transition.validate()?;
    animation_track(animation.map(|value| *value))?;

    Ok(())
}
