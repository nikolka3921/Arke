//! Arke: panes of glass. A [`Glass`] shows what was painted before it, blurred and bent along its
//! edge, under a tint, a rim of light and a shadow of its own.
//!
//! A renderer draws one in passes: it copies the part of the frame the pane can show, shrinks the
//! copy, blurs it across and down, and draws the pane from both copies over the frame. This module
//! works out what those passes need, so that every renderer draws the same glass.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Bounds, ContentMask, Corners, DrawOrder, Hsla, Pixels, Rgba, ScaledPixels, Size};

/// How far a Gaussian reaches before what it adds can't be seen, in standard deviations.
const BLUR_REACH: f32 = 3.0;
/// The widest blur, in pixels of the shrunk copy, the blur passes are asked for.
const WIDEST_SCRATCH_BLUR: f32 = 4.0;
/// The most the copy is shrunk.
const MOST_DOWNSAMPLE: u32 = 16;

/// The look of a pane of glass. Lengths are in window pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GlassStyle {
    /// The standard deviation of the blur of what is behind the pane.
    pub blur: Pixels,
    /// The farthest the edge moves what is behind it.
    pub refraction: Pixels,
    /// How far in from the edge the pane bends what is behind it.
    pub lens: Pixels,
    /// How much of its color what is behind the pane keeps: 1 is all of it, more is more vivid.
    pub saturation: f32,
    /// Laid over what is behind the pane.
    pub tint: Hsla,
    /// How opaque the pane is, in the tint's color, where the window has nothing behind it: what is
    /// behind the window can't be blurred, so a pane with text on it needs to cover it. From 0 to 1.
    pub backing: f32,
    /// The light along the edge, brightest at the top left and the bottom right.
    pub rim: Hsla,
    /// How wide that light is.
    pub rim_width: Pixels,
    /// The pane's shadow, drawn only outside it so that it doesn't darken the glass.
    pub shadow: Hsla,
    /// The standard deviation of the shadow's blur.
    pub shadow_blur: Pixels,
    /// How far below the pane its shadow falls.
    pub shadow_offset: Pixels,
}

/// A pane of glass in a scene, in device pixels.
#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Glass {
    pub order: DrawOrder,
    pub blur: ScaledPixels,
    /// The pane.
    pub bounds: Bounds<ScaledPixels>,
    /// Everything the pane shows or draws on: the pane, its shadow and what its blur takes in.
    pub reach: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub tint: Hsla,
    pub rim: Hsla,
    pub shadow: Hsla,
    pub refraction: ScaledPixels,
    pub lens: ScaledPixels,
    pub saturation: f32,
    pub rim_width: ScaledPixels,
    pub shadow_blur: ScaledPixels,
    pub shadow_offset: ScaledPixels,
    pub opacity: f32,
    pub backing: f32,
    pub pad: u32, // align to 8 bytes
}

impl Glass {
    /// A pane at `bounds`, drawn at `scale_factor` device pixels to a window pixel.
    pub fn new(
        bounds: Bounds<ScaledPixels>,
        corner_radii: Corners<ScaledPixels>,
        content_mask: ContentMask<ScaledPixels>,
        style: &GlassStyle,
        opacity: f32,
        scale_factor: f32,
    ) -> Self {
        let mut glass = Self {
            order: 0,
            blur: style.blur.scale(scale_factor),
            bounds,
            reach: bounds,
            content_mask,
            corner_radii,
            tint: style.tint,
            rim: style.rim,
            shadow: style.shadow,
            refraction: style.refraction.scale(scale_factor),
            lens: style.lens.scale(scale_factor),
            saturation: style.saturation,
            rim_width: style.rim_width.scale(scale_factor),
            shadow_blur: style.shadow_blur.scale(scale_factor),
            shadow_offset: style.shadow_offset.scale(scale_factor),
            opacity,
            backing: style.backing,
            pad: 0,
        };
        let reach = glass.blur_reach().max(glass.shadow_reach());
        glass.reach = bounds.dilate(ScaledPixels(reach));
        glass
    }

    fn blur_reach(&self) -> f32 {
        (self.blur.0 * BLUR_REACH).ceil()
    }

    fn shadow_reach(&self) -> f32 {
        if self.shadow.a <= 0.0 {
            return 0.0;
        }
        (self.shadow_blur.0 * BLUR_REACH + self.shadow_offset.0.abs()).ceil()
    }
}

/// A rectangle of whole pixels, from its left and top edge up to its right and bottom edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(missing_docs)]
pub struct PixelRect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl PixelRect {
    /// The whole pixels `bounds` touches within `limit`, if it touches any.
    fn covering(bounds: Bounds<ScaledPixels>, limit: Size<u32>) -> Option<Self> {
        let rect = Self {
            left: bounds.left().0.max(0.0).floor() as u32,
            top: bounds.top().0.max(0.0).floor() as u32,
            right: (bounds.right().0.max(0.0).ceil() as u32).min(limit.width),
            bottom: (bounds.bottom().0.max(0.0).ceil() as u32).min(limit.height),
        };
        (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
    }

    fn as_floats(self) -> [f32; 4] {
        [self.left, self.top, self.right, self.bottom].map(|edge| edge as f32)
    }

    /// The smallest rectangle that holds both.
    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// What the shaders of a pane's passes read, laid out as they declare it. Colors are straight sRGB.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C, align(16))]
#[expect(missing_docs)]
pub struct GlassParams {
    /// The pane: left, top, width, height.
    pub shape: [f32; 4],
    /// Top left, top right, bottom right, bottom left.
    pub corner_radii: [f32; 4],
    /// What the last pass draws: left, top, right, bottom.
    pub target: [f32; 4],
    /// What was copied of the frame: left, top, right, bottom.
    pub region: [f32; 4],
    pub tint: [f32; 4],
    pub rim: [f32; 4],
    pub shadow: [f32; 4],
    pub frame_size: [f32; 2],
    pub scratch_size: [f32; 2],
    /// The standard deviation of the blur in pixels of the shrunk copy.
    pub scratch_blur: f32,
    /// How many pixels of the frame, across and down, make one of the shrunk copy.
    pub downsample: f32,
    /// How much of the blurred copy to show over the sharp one.
    pub blur_mix: f32,
    pub opacity: f32,
    pub refraction: f32,
    pub lens: f32,
    pub saturation: f32,
    pub rim_width: f32,
    pub shadow_blur: f32,
    pub shadow_offset: f32,
    pub backing: f32,
    pub pad: f32,
}

/// How to draw one pane in a frame.
#[derive(Clone, Copy, Debug)]
pub struct GlassPlan {
    /// The part of the frame to copy before the first pass, to the same place in the copy.
    pub copy: PixelRect,
    /// Whether the blur passes are needed.
    pub blurred: bool,
    /// What the shaders read.
    pub params: GlassParams,
}

impl GlassPlan {
    /// The plan for `glass` in a frame of `frame_size`, or `None` when none of it shows.
    pub fn new(glass: &Glass, frame_size: Size<u32>) -> Option<Self> {
        let mask = glass.content_mask.bounds;
        let shape = PixelRect::covering(glass.bounds.intersect(&mask), frame_size);
        let shadow = glass.bounds.dilate(ScaledPixels(glass.shadow_reach()));
        let target = PixelRect::covering(shadow.intersect(&mask), frame_size)?;
        let sampled = shape.and_then(|_| {
            let sampled = glass.bounds.dilate(ScaledPixels(glass.blur_reach()));
            PixelRect::covering(sampled, frame_size)
        });

        let mut downsample = 2;
        while glass.blur.0 / downsample as f32 > WIDEST_SCRATCH_BLUR && downsample < MOST_DOWNSAMPLE
        {
            downsample *= 2;
        }
        // A blur of less than this would only show the softness of the shrunk copy.
        let blurred = glass.blur.0 >= 0.25 && sampled.is_some();
        let scratch = scratch_size(frame_size);
        let half_edge = glass.bounds.size.width.0.min(glass.bounds.size.height.0) / 2.0;
        let max_radius = half_edge.max(0.0);
        let radii = &glass.corner_radii;

        Some(Self {
            copy: sampled.map_or(target, |sampled| sampled.union(target)),
            blurred,
            params: GlassParams {
                shape: [
                    glass.bounds.origin.x.0,
                    glass.bounds.origin.y.0,
                    glass.bounds.size.width.0,
                    glass.bounds.size.height.0,
                ],
                corner_radii: [
                    radii.top_left,
                    radii.top_right,
                    radii.bottom_right,
                    radii.bottom_left,
                ]
                .map(|radius| radius.0.min(max_radius)),
                target: target.as_floats(),
                region: sampled.unwrap_or(target).as_floats(),
                tint: color(glass.tint),
                rim: color(glass.rim),
                shadow: color(glass.shadow),
                frame_size: [frame_size.width as f32, frame_size.height as f32],
                scratch_size: [scratch.width as f32, scratch.height as f32],
                scratch_blur: glass.blur.0 / downsample as f32,
                downsample: downsample as f32,
                blur_mix: if blurred {
                    (glass.blur.0 / 2.0).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                opacity: glass.opacity.clamp(0.0, 1.0),
                refraction: glass.refraction.0,
                lens: glass.lens.0.min(half_edge).max(1.0),
                saturation: glass.saturation,
                rim_width: glass.rim_width.0,
                shadow_blur: glass.shadow_blur.0,
                shadow_offset: glass.shadow_offset.0,
                backing: glass.backing.clamp(0.0, 1.0),
                pad: 0.0,
            },
        })
    }
}

/// The size of the two textures the blur passes draw to, for a frame of `frame_size`: the copy is
/// always shrunk to at most half.
pub fn scratch_size(frame_size: Size<u32>) -> Size<u32> {
    Size {
        width: frame_size.width.div_ceil(2).max(1),
        height: frame_size.height.div_ceil(2).max(1),
    }
}

fn color(color: Hsla) -> [f32; 4] {
    let Rgba { r, g, b, a } = color.to_rgb();
    [r, g, b, a]
}
