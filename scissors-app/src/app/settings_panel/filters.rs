//! The picture and sound filters in the inspector.
//!
//! There is no separate on/off control: a slider at its neutral value leaves the filter out, and
//! moving it away turns the filter on.

use super::{
    ClickEvent, Context, ConversionConfig, DragMoveEvent, ScissorsRoot, Window,
    range_value_for_key, timeline_slider_percent_from_bounds,
};
use crate::app::m3::{self, M3Text};
use crate::app::theme;
use crate::material::{ColorScheme, typography};
use crate::settings::{
    AudioScalarFilter, DeinterlaceMode, FilterStrength, FilterValue, VideoScalarFilter,
    apply_audio_compressor, apply_audio_normalize, apply_audio_scalar_filter, apply_audio_volume,
    apply_video_deinterlace, apply_video_denoise, apply_video_grayscale, apply_video_scalar_filter,
};
use gpui::{
    AppContext, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder,
};
use scissors_core::capabilities::AvailableFilters;

const STRENGTHS: [FilterStrength; 3] = [
    FilterStrength::Low,
    FilterStrength::Medium,
    FilterStrength::High,
];
const DEINTERLACE_MODES: [DeinterlaceMode; 3] = [
    DeinterlaceMode::Off,
    DeinterlaceMode::Auto,
    DeinterlaceMode::On,
];

/// Strengths used by the filters that only have a switch.
const DEBAND_STRENGTH: i32 = 25;
const VIGNETTE_STRENGTH: i32 = 35;
const LIMITER_CEILING: i32 = -1;

/// Which setting a slider changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FilterTarget {
    Video(VideoScalarFilter),
    Volume,
    Audio(AudioScalarFilter),
}

impl FilterTarget {
    fn apply(self, config: &mut ConversionConfig, enabled: bool, value: i32) -> bool {
        match self {
            Self::Video(filter) => apply_video_scalar_filter(config, filter, enabled, value),
            Self::Audio(filter) => apply_audio_scalar_filter(config, filter, enabled, value),
            Self::Volume => {
                u32::try_from(value).is_ok_and(|value| apply_audio_volume(config, value))
            }
        }
    }
}

/// How a slider writes its value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ValueFormat {
    /// The distance from neutral, like `−12`.
    Offset,
    /// The number and a unit, like `35%`.
    Unit(&'static str),
    /// Like `Unit`, with a sign on both sides of zero.
    SignedUnit(&'static str),
    /// Like `Unit`, reading `Off` at neutral.
    UnitOrOff(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FilterSlider {
    id: &'static str,
    label: &'static str,
    target: FilterTarget,
    value: i32,
    min: i32,
    max: i32,
    /// The value that leaves the picture or sound alone.
    neutral: i32,
    /// What the setting goes back to when the filter is off.
    stored_default: i32,
    format: ValueFormat,
    available: bool,
}

impl FilterSlider {
    fn text(&self) -> String {
        match self.format {
            ValueFormat::Offset => signed(self.value - self.neutral, false),
            ValueFormat::Unit(unit) => format!("{}{unit}", signed(self.value, false)),
            ValueFormat::SignedUnit(unit) => format!("{}{unit}", signed(self.value, true)),
            ValueFormat::UnitOrOff(_) if self.value == self.neutral => "Off".to_string(),
            ValueFormat::UnitOrOff(unit) => format!("{}{unit}", self.value),
        }
    }

    /// Moves the slider to `value`. At neutral the filter turns off and forgets its strength.
    fn set(self, root: &mut ScissorsRoot, value: i32, cx: &mut Context<ScissorsRoot>) {
        let enabled = value != self.neutral;
        let stored = if enabled || self.target == FilterTarget::Volume {
            value
        } else {
            self.stored_default
        };
        let changed = root.update_clip_selection_settings(move |config| {
            self.target.apply(config, enabled, stored)
        });
        if changed {
            root.defer_filter_preview_reconfigure(cx);
            cx.notify();
        }
    }

    fn value_for_key(self, key: &str) -> Option<i32> {
        let offset = u32::try_from(self.value.clamp(self.min, self.max) - self.min).ok()?;
        let span = u32::try_from(self.max - self.min).ok()?;
        let next = range_value_for_key(offset, 0, span, key)?;
        i32::try_from(next).ok().map(|next| next + self.min)
    }

    fn value_at(self, fraction: f64) -> i32 {
        let span = f64::from(self.max - self.min);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "The value is rounded and stays between two i32 bounds."
        )]
        {
            fraction
                .clamp(0.0, 1.0)
                .mul_add(span, f64::from(self.min))
                .round() as i32
        }
    }
}

/// A number with a real minus sign, and a plus sign when `plus` is set.
fn signed(value: i32, plus: bool) -> String {
    let sign = match value {
        ..=-1 => "−",
        0 => "",
        1.. => {
            if plus {
                "+"
            } else {
                ""
            }
        }
    };
    format!("{sign}{}", value.unsigned_abs())
}

struct FilterDragPreview;

impl gpui::Render for FilterDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
    }
}

/// The value a slider shows: the stored strength, or neutral while the filter is off.
fn shown<T: Copy + TryInto<i32>>(filter: FilterValue<T>, neutral: i32) -> i32 {
    if filter.enabled {
        filter.value.try_into().unwrap_or(neutral)
    } else {
        neutral
    }
}

fn color_sliders(config: &ConversionConfig, available: &AvailableFilters) -> [FilterSlider; 6] {
    let filters = config.video_filters;
    let slider = |id, label, filter, value, min, max, neutral, format, available| FilterSlider {
        id,
        label,
        target: FilterTarget::Video(filter),
        value,
        min,
        max,
        neutral,
        stored_default: neutral,
        format,
        available,
    };
    [
        slider(
            "filter-brightness",
            "Brightness",
            VideoScalarFilter::Brightness,
            shown(filters.color.brightness, 0),
            -100,
            100,
            0,
            ValueFormat::Offset,
            available.eq,
        ),
        slider(
            "filter-contrast",
            "Contrast",
            VideoScalarFilter::Contrast,
            shown(filters.color.contrast, 100),
            0,
            200,
            100,
            ValueFormat::Offset,
            available.eq,
        ),
        slider(
            "filter-saturation",
            "Saturation",
            VideoScalarFilter::Saturation,
            shown(filters.color.saturation, 100),
            0,
            300,
            100,
            ValueFormat::Unit("%"),
            available.eq,
        ),
        slider(
            "filter-gamma",
            "Gamma",
            VideoScalarFilter::Gamma,
            shown(filters.color.gamma, 100),
            10,
            300,
            100,
            ValueFormat::Unit("%"),
            available.eq,
        ),
        slider(
            "filter-hue",
            "Hue",
            VideoScalarFilter::Hue,
            shown(filters.hue, 0),
            -180,
            180,
            0,
            ValueFormat::Unit("°"),
            available.hue,
        ),
        slider(
            "filter-temperature",
            "Temperature",
            VideoScalarFilter::Temperature,
            shown(filters.temperature, 6500),
            2000,
            12_000,
            6500,
            ValueFormat::Unit(" K"),
            available.colortemperature,
        ),
    ]
}

fn detail_sliders(config: &ConversionConfig, available: &AvailableFilters) -> [FilterSlider; 2] {
    let filters = config.video_filters;
    let slider = |id, label, filter, value, stored_default, available| FilterSlider {
        id,
        label,
        target: FilterTarget::Video(filter),
        value,
        min: 0,
        max: 100,
        neutral: 0,
        stored_default,
        format: ValueFormat::Unit("%"),
        available,
    };
    [
        slider(
            "filter-sharpen",
            "Sharpen",
            VideoScalarFilter::Sharpen,
            shown(filters.sharpen, 0),
            25,
            available.unsharp,
        ),
        slider(
            "filter-blur",
            "Blur",
            VideoScalarFilter::GaussianBlur,
            shown(filters.gaussian_blur, 0),
            20,
            available.gblur,
        ),
    ]
}

fn volume_slider(config: &ConversionConfig, available: &AvailableFilters) -> FilterSlider {
    FilterSlider {
        id: "filter-volume",
        label: "Volume",
        target: FilterTarget::Volume,
        value: i32::try_from(config.audio_volume).unwrap_or(200),
        min: 0,
        max: 200,
        neutral: 100,
        stored_default: 100,
        format: ValueFormat::Unit("%"),
        available: available.volume,
    }
}

fn tone_sliders(config: &ConversionConfig, available: &AvailableFilters) -> [FilterSlider; 7] {
    let filters = config.audio_filters;
    let slider =
        |id, label, filter, value, (min, max), (neutral, stored_default), format, available| {
            FilterSlider {
                id,
                label,
                target: FilterTarget::Audio(filter),
                value,
                min,
                max,
                neutral,
                stored_default,
                format,
                available,
            }
        };
    [
        slider(
            "filter-bass",
            "Bass",
            AudioScalarFilter::Bass,
            shown(filters.bass, 0),
            (-20, 20),
            (0, 0),
            ValueFormat::SignedUnit(" dB"),
            available.bass,
        ),
        slider(
            "filter-treble",
            "Treble",
            AudioScalarFilter::Treble,
            shown(filters.treble, 0),
            (-20, 20),
            (0, 0),
            ValueFormat::SignedUnit(" dB"),
            available.treble,
        ),
        slider(
            "filter-high-pass",
            "High-pass",
            AudioScalarFilter::HighPass,
            shown(filters.high_pass, 20),
            (20, 2000),
            (20, 80),
            ValueFormat::UnitOrOff(" Hz"),
            available.highpass,
        ),
        slider(
            "filter-low-pass",
            "Low-pass",
            AudioScalarFilter::LowPass,
            shown(filters.low_pass, 20_000),
            (1000, 20_000),
            (20_000, 16_000),
            ValueFormat::UnitOrOff(" Hz"),
            available.lowpass,
        ),
        slider(
            "filter-noise-reduction",
            "Noise reduction",
            AudioScalarFilter::NoiseReduction,
            shown(filters.noise_reduction, 0),
            (0, 30),
            (0, 12),
            ValueFormat::UnitOrOff(" dB"),
            available.afftdn,
        ),
        slider(
            "filter-de-essing",
            "De-essing",
            AudioScalarFilter::DeEsser,
            shown(filters.de_esser, 0),
            (0, 100),
            (0, 35),
            ValueFormat::Unit("%"),
            available.deesser,
        ),
        slider(
            "filter-stereo-width",
            "Stereo width",
            AudioScalarFilter::StereoWidth,
            shown(filters.stereo_width, 100),
            (0, 200),
            (100, 100),
            ValueFormat::Unit("%"),
            available.stereotools,
        ),
    ]
}

/// The picture filter groups.
pub(in crate::app) fn video_filter_groups(
    config: &ConversionConfig,
    disabled: bool,
    is_image: bool,
    available: &AvailableFilters,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let filters = config.video_filters;
    let color = color_sliders(config, available);
    let detail = detail_sliders(config, available);
    let color = color.map(|slider| filter_slider(slider, disabled, scheme, cx));
    let detail = detail.map(|slider| filter_slider(slider, disabled, scheme, cx));
    let denoise = filter_choice(
        "filter-denoise",
        "Denoise",
        &["Off", "Low", "Medium", "High"],
        strength_index(filters.denoise_enabled, filters.denoise_strength),
        !disabled && available.hqdn3d,
        |config, index| {
            let strength = strength_at(index);
            apply_video_denoise(config, strength.is_some(), strength.unwrap_or_default())
        },
        scheme,
        window,
        cx,
    );
    let deinterlace = (!is_image).then(|| {
        filter_choice(
            "filter-deinterlace",
            "Deinterlace",
            &["Off", "Auto", "On"],
            DEINTERLACE_MODES
                .iter()
                .position(|mode| *mode == filters.deinterlace)
                .unwrap_or_default(),
            !disabled && available.bwdif,
            |config, index| apply_video_deinterlace(config, DEINTERLACE_MODES[index]),
            scheme,
            window,
            cx,
        )
    });
    let deband = filter_switch(
        "filter-deband",
        "Deband",
        filters.deband.enabled,
        !disabled && available.deband,
        |config, on| {
            apply_video_scalar_filter(config, VideoScalarFilter::Deband, on, DEBAND_STRENGTH)
        },
        scheme,
        window,
        cx,
    );
    let vignette = filter_switch(
        "filter-vignette",
        "Vignette",
        filters.vignette.enabled,
        !disabled && available.vignette,
        |config, on| {
            apply_video_scalar_filter(config, VideoScalarFilter::Vignette, on, VIGNETTE_STRENGTH)
        },
        scheme,
        window,
        cx,
    );
    let grayscale = filter_switch(
        "filter-grayscale",
        "Grayscale",
        filters.grayscale,
        !disabled && available.hue,
        apply_video_grayscale,
        scheme,
        window,
        cx,
    );

    groups()
        .debug_selector(|| "video-filters".to_string())
        .child(group("Color and tone", scheme).children(color))
        .child(
            group("Detail and style", scheme)
                .children(detail)
                .child(denoise)
                .children(deinterlace)
                .child(deband)
                .child(vignette)
                .child(grayscale),
        )
}

/// The sound filter groups.
pub(in crate::app) fn audio_filter_groups(
    config: &ConversionConfig,
    disabled: bool,
    available: &AvailableFilters,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let filters = config.audio_filters;
    let volume = filter_slider(volume_slider(config, available), disabled, scheme, cx);
    let tone =
        tone_sliders(config, available).map(|slider| filter_slider(slider, disabled, scheme, cx));
    let compressor = filter_choice(
        "filter-compressor",
        "Compressor",
        &["Off", "Gentle", "Balanced", "Strong"],
        strength_index(filters.compressor_enabled, filters.compressor_strength),
        !disabled && available.acompressor,
        |config, index| {
            let strength = strength_at(index);
            apply_audio_compressor(config, strength.is_some(), strength.unwrap_or_default())
        },
        scheme,
        window,
        cx,
    );
    let normalize = filter_switch(
        "filter-normalize",
        "Normalize",
        config.audio_normalize,
        !disabled && available.loudnorm,
        apply_audio_normalize,
        scheme,
        window,
        cx,
    );
    let limiter = filter_switch(
        "filter-limiter",
        "Limiter",
        filters.limiter.enabled,
        !disabled && available.alimiter,
        |config, on| {
            apply_audio_scalar_filter(config, AudioScalarFilter::Limiter, on, LIMITER_CEILING)
        },
        scheme,
        window,
        cx,
    );

    groups()
        .debug_selector(|| "audio-filters".to_string())
        .child(
            group("Level and dynamics", scheme)
                .child(volume)
                .child(compressor)
                .child(normalize)
                .child(limiter),
        )
        .child(group("Tone and repair", scheme).children(tone))
}

fn groups() -> gpui::Div {
    div().flex_none().flex().flex_col().gap(theme::ui_rem(14.0))
}

fn group(name: &'static str, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(6.0))
        .child(m3::section_heading(name, scheme))
}

/// Position in an "Off, …" choice.
fn strength_index(enabled: bool, strength: FilterStrength) -> usize {
    if !enabled {
        return 0;
    }
    STRENGTHS
        .iter()
        .position(|candidate| *candidate == strength)
        .map_or(0, |index| index + 1)
}

fn strength_at(index: usize) -> Option<FilterStrength> {
    index
        .checked_sub(1)
        .and_then(|index| STRENGTHS.get(index))
        .copied()
}

fn filter_slider(
    slider: FilterSlider,
    disabled: bool,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let enabled = !disabled && slider.available;
    let control = m3::Slider::new(
        slider.id,
        slider.label,
        f64::from(slider.value),
        f64::from(slider.min),
        f64::from(slider.max),
    )
    .value_text(slider.text())
    .enabled(enabled)
    .build(scheme)
    .debug_selector(move || slider.id.to_string());
    if !enabled {
        return control;
    }
    let step = |action, key: &'static str| {
        let owner = cx.entity();
        (
            action,
            move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut gpui::App| {
                owner.update(cx, |root, cx| {
                    if let Some(value) = slider.value_for_key(key) {
                        slider.set(root, value, cx);
                    }
                });
            },
        )
    };
    let (increment, on_increment) = step(gpui::AccessibleAction::Increment, "right");
    let (decrement, on_decrement) = step(gpui::AccessibleAction::Decrement, "left");
    control
        .on_a11y_action(increment, on_increment)
        .on_a11y_action(decrement, on_decrement)
        .on_drag(slider, |_, _, _, cx| cx.new(|_| FilterDragPreview))
        .on_drag_move(
            cx.listener(move |root, event: &DragMoveEvent<FilterSlider>, _, cx| {
                // Every slider hears every drag; only the one being dragged answers.
                if event.drag(cx).id == slider.id {
                    let fraction =
                        timeline_slider_percent_from_bounds(event.event.position, event.bounds);
                    slider.set(root, slider.value_at(fraction), cx);
                }
            }),
        )
        .on_click(cx.listener(move |root, event: &ClickEvent, _, cx| {
            if event.click_count() == 2 {
                slider.set(root, slider.neutral, cx);
            }
        }))
        .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
            if let Some(value) = slider.value_for_key(event.keystroke.key.as_str()) {
                slider.set(root, value, cx);
                cx.stop_propagation();
            }
        }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "A choice is described by its labels, state and the setting it changes."
)]
fn filter_choice(
    id: &'static str,
    label: &'static str,
    options: &[&'static str],
    selected: usize,
    enabled: bool,
    apply: fn(&mut ConversionConfig, usize) -> bool,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    div()
        .pt(theme::ui_rem(4.0))
        .flex()
        .flex_col()
        .gap(theme::ui_rem(4.0))
        .child(div().m3_type(typography::BODY_MEDIUM).child(label))
        .child(
            m3::SegmentedButton::new(id, label, options.iter().copied())
                .selected(Some(selected))
                .enabled(enabled)
                .fit_labels()
                .on_select(cx.listener(move |root, index: &usize, _, cx| {
                    let index = *index;
                    if root.update_clip_selection_settings(move |config| apply(config, index)) {
                        root.defer_filter_preview_reconfigure(cx);
                        cx.notify();
                    }
                }))
                .build(scheme, window, cx),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "A switch is described by its label, state and the setting it changes."
)]
fn filter_switch(
    id: &'static str,
    label: &'static str,
    on: bool,
    enabled: bool,
    apply: fn(&mut ConversionConfig, bool) -> bool,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    m3::SwitchRow::new(id, label, on)
        .enabled(enabled)
        .build(scheme, window, cx)
        .debug_selector(move || id.to_string())
        .when(enabled, |row| {
            row.on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                if root.update_clip_selection_settings(move |config| apply(config, !on)) {
                    root.defer_filter_preview_reconfigure(cx);
                    cx.notify();
                }
            }))
        })
}

/// Whether anything on the inspector's Video tab differs from a fresh clip.
pub(in crate::app) fn video_filters_are_default(config: &ConversionConfig) -> bool {
    config.video_filters == crate::settings::VideoFiltersConfig::default()
}

/// Whether anything on the inspector's Audio tab differs from a fresh clip.
pub(in crate::app) fn audio_filters_are_default(config: &ConversionConfig) -> bool {
    config.audio_volume == crate::settings::DEFAULT_AUDIO_VOLUME
        && !config.audio_normalize
        && config.audio_filters == crate::settings::AudioFiltersConfig::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{reset_audio_filters, reset_video_filters};

    #[test]
    fn reset_is_available_for_saved_values_even_when_the_filter_is_off() {
        let mut config = ConversionConfig::default();
        assert!(audio_filters_are_default(&config));
        config.audio_filters.bass.value = 4;
        assert!(!audio_filters_are_default(&config));
        assert!(reset_audio_filters(&mut config));
        assert!(audio_filters_are_default(&config));
        assert!(video_filters_are_default(&config));
        config.video_filters.deband.enabled = true;
        assert!(!video_filters_are_default(&config));
        assert!(reset_video_filters(&mut config));
        assert!(video_filters_are_default(&config));
    }

    #[test]
    fn filters_that_are_off_sit_at_neutral_and_store_the_default() {
        let config = ConversionConfig::default();
        let available = AvailableFilters::default();
        let sliders = color_sliders(&config, &available)
            .into_iter()
            .chain(detail_sliders(&config, &available))
            .chain([volume_slider(&config, &available)])
            .chain(tone_sliders(&config, &available));
        for slider in sliders {
            assert_eq!(slider.value, slider.neutral, "{}", slider.id);
            assert!((slider.min..=slider.max).contains(&slider.neutral));
            // Turning a filter off again must leave the settings as they were.
            let mut config = ConversionConfig::default();
            slider
                .target
                .apply(&mut config, false, slider.stored_default);
            assert_eq!(config, ConversionConfig::default(), "{}", slider.id);
        }
    }

    #[test]
    fn values_read_as_offsets_units_or_off() {
        let mut config = ConversionConfig::default();
        let available = AvailableFilters::default();
        config.video_filters.color.contrast = FilterValue {
            enabled: true,
            value: 88,
        };
        config.audio_filters.bass = FilterValue {
            enabled: true,
            value: 3,
        };
        assert_eq!(color_sliders(&config, &available)[1].text(), "−12");
        let tone = tone_sliders(&config, &available);
        assert_eq!(tone[0].text(), "+3 dB");
        assert_eq!(tone[1].text(), "0 dB");
        assert_eq!(tone[2].text(), "Off");
    }

    #[test]
    fn the_choice_starts_with_off() {
        assert_eq!(strength_index(false, FilterStrength::High), 0);
        assert_eq!(strength_index(true, FilterStrength::High), 3);
        assert_eq!(strength_at(0), None);
        assert_eq!(strength_at(1), Some(FilterStrength::Low));
    }
}
