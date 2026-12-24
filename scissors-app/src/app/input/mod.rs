use super::primitives::color;
use super::*;

mod actions;
mod element;
mod entity;
mod runtime;
mod text;

pub(super) use element::{ScissorsTextInputColors, ScissorsTextInputSpec, m3_text_input};
#[cfg(test)]
pub(super) use element::{should_capture_text_input_drag, should_handle_text_input};
pub(super) use runtime::{
    LivestreamField, ScissorsTextInputKind, ScissorsTextInputMetrics, ScissorsTextInputRuntime,
    ScissorsTextInputUiState, ScissorsTimecodeInputDraft, clamp_text_input_scroll_x,
    text_input_scroll_x_for_cursor,
};
