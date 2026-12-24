//! Solid type, exposed as the Material 3 type scale: 15 roles (display, headline, title, body,
//! label × large, medium, small) plus the two one-off titles of the editor.
//!
//! Solid has few sizes: 14px for controls and body text, 13px for captions and section headings,
//! 12px for tags and the ruler, 16px and 22px for titles. Line height is 1.35 throughout.
//!
//! Sizes are logical pixels at 100% UI scale. Convert them with [`crate::theme::ui_rem`] so they
//! follow the user's scale preset.

use gpui::FontWeight;

/// Brand and plain typeface family (`--md-ref-typeface-brand` / `--md-ref-typeface-plain`).
pub const TYPEFACE: &str = "Inter";
/// Monospaced face for console output, such as encoder logs.
pub const MONO_TYPEFACE: &str = "Roboto Mono";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeStyle {
    pub size: f32,
    pub line_height: f32,
    /// Letter spacing in logical pixels. GPUI has no tracking control yet, so components don't
    /// apply this. It is kept so the tokens stay a complete copy of the spec.
    pub tracking: f32,
    pub weight: FontWeight,
}

const fn style(size: f32, line_height: f32, tracking: f32, weight: FontWeight) -> TypeStyle {
    TypeStyle {
        size,
        line_height,
        tracking,
        weight,
    }
}

const REGULAR: FontWeight = FontWeight::NORMAL;
const MEDIUM: FontWeight = FontWeight::MEDIUM;
const SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;
const BOLD: FontWeight = FontWeight::BOLD;

/// Scan progress percentage.
pub const DISPLAY_LARGE: TypeStyle = style(64.0, 68.0, 0.0, BOLD);
/// Export progress percentage.
pub const DISPLAY_MEDIUM: TypeStyle = style(44.0, 48.0, 0.0, BOLD);
pub const DISPLAY_SMALL: TypeStyle = style(36.0, 42.0, 0.0, BOLD);
pub const HEADLINE_LARGE: TypeStyle = style(32.0, 40.0, 0.0, BOLD);
pub const HEADLINE_MEDIUM: TypeStyle = style(28.0, 36.0, 0.0, BOLD);
pub const HEADLINE_SMALL: TypeStyle = style(22.0, 30.0, 0.0, BOLD);
/// Dialog and sheet titles.
pub const TITLE_LARGE: TypeStyle = style(22.0, 30.0, 0.0, BOLD);
/// Panel titles.
pub const TITLE_MEDIUM: TypeStyle = style(16.0, 22.0, 0.0, SEMIBOLD);
/// Control values and names that need weight.
pub const TITLE_SMALL: TypeStyle = style(14.0, 19.0, 0.0, SEMIBOLD);
pub const BODY_LARGE: TypeStyle = style(16.0, 22.0, 0.0, REGULAR);
pub const BODY_MEDIUM: TypeStyle = style(14.0, 19.0, 0.0, REGULAR);
/// Captions and helper text.
pub const BODY_SMALL: TypeStyle = style(13.0, 18.0, 0.0, REGULAR);
/// Buttons and other control labels.
pub const LABEL_LARGE: TypeStyle = style(14.0, 19.0, 0.0, MEDIUM);
/// Section headings.
pub const LABEL_MEDIUM: TypeStyle = style(13.0, 18.0, 0.0, SEMIBOLD);
/// Tags over footage, tooltips and the ruler.
pub const LABEL_SMALL: TypeStyle = style(12.0, 16.0, 0.0, MEDIUM);

/// The project name in the header.
pub const PROJECT_TITLE: TypeStyle = style(17.0, 23.0, 0.0, SEMIBOLD);
/// The playhead position under the preview.
pub const TIMECODE: TypeStyle = style(18.0, 24.0, 0.0, SEMIBOLD);
/// The two readings of a word in the transcript comparison.
pub const WORD_COMPARISON: TypeStyle = style(30.0, 57.0, 0.0, REGULAR);
/// A single line of captions below the recording.
pub const VIDEO_CAPTION: TypeStyle = style(18.0, 30.0, 0.0, REGULAR);
/// A word in the speech transcript.
pub const TRANSCRIPT: TypeStyle = style(20.0, 27.0, 0.0, REGULAR);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_outweigh_controls_and_controls_outweigh_body_text() {
        for (heavier, lighter) in [
            (TITLE_LARGE, TITLE_MEDIUM),
            (TITLE_MEDIUM, LABEL_LARGE),
            (TITLE_SMALL, LABEL_LARGE),
            (LABEL_LARGE, BODY_MEDIUM),
        ] {
            assert!(heavier.weight > lighter.weight, "{heavier:?} {lighter:?}");
        }
    }

    #[test]
    fn every_role_has_a_line_height_taller_than_its_size() {
        for role in [
            DISPLAY_LARGE,
            DISPLAY_MEDIUM,
            DISPLAY_SMALL,
            HEADLINE_LARGE,
            HEADLINE_MEDIUM,
            HEADLINE_SMALL,
            TITLE_LARGE,
            TITLE_MEDIUM,
            TITLE_SMALL,
            BODY_LARGE,
            BODY_MEDIUM,
            BODY_SMALL,
            LABEL_LARGE,
            LABEL_MEDIUM,
            LABEL_SMALL,
            PROJECT_TITLE,
            TIMECODE,
            TRANSCRIPT,
        ] {
            assert!(role.line_height > role.size, "{role:?}");
        }
    }
}
