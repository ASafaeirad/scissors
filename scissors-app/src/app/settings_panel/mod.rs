//! Picture and sound settings of a clip, as groups the inspector stacks.
use super::{
    ClickEvent, Context, ConversionConfig, DragMoveEvent, ScissorsRoot, Window,
    timeline_slider_percent_from_bounds,
};

mod filters;
mod shared;

pub(super) use filters::*;
pub(super) use shared::*;
