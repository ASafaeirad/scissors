//! Design tokens: the Solid design system under Material Design 3 role names.
//!
//! Solid is a neutral look with one accent, two radii (8 and 14), 40px controls and no outlines.
//! The M3 names stay because the components in `app::m3` are written against them.
//!
//! This module holds data only: color schemes, type scale, shape, state layers, motion,
//! spacing and the bundled icons. The GPUI components that consume it live in
//! `app::m3`.
//!
//! Values are logical pixels at 100% UI scale. Convert lengths with [`crate::theme::ui_rem`].

pub mod color;
pub mod icons;
pub mod motion;
pub mod shape;
pub mod spacing;
pub mod state;
pub mod typography;

pub use color::{ColorScheme, accent_preset_schemes, scheme, scheme_from_accent};
pub use icons::Symbol;
pub use typography::TypeStyle;
