//! Solid corner radii under the Material 3 names, in logical pixels.
//!
//! Solid has two main radii: 8 for controls and 14 for panels and dialogs. The larger M3 steps
//! all resolve to the panel radius, and pills are only for switches and radio marks.

pub const CORNER_NONE: f32 = 0.0;
/// Handles, playhead edges and split marks.
pub const CORNER_HANDLE: f32 = 2.0;
pub const CORNER_EXTRA_SMALL: f32 = 4.0;
/// Things nested in a control: segments, menu items, tags, checkboxes.
pub const CORNER_SLIM: f32 = 6.0;
/// Controls, media and clips.
pub const CORNER_SMALL: f32 = 8.0;
pub const CORNER_MEDIUM: f32 = 8.0;
/// Panels and dialogs.
pub const CORNER_LARGE: f32 = 14.0;
pub const CORNER_LARGE_INCREASED: f32 = 14.0;
pub const CORNER_EXTRA_LARGE: f32 = 14.0;
pub const CORNER_EXTRA_LARGE_INCREASED: f32 = 14.0;
pub const CORNER_EXTRA_EXTRA_LARGE: f32 = 14.0;
/// Pill shape. Large enough that GPUI clamps it to half the element's shorter side.
pub const CORNER_FULL: f32 = 9999.0;
