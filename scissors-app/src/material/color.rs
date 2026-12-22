//! Solid colors, exposed as Material 3 roles.
//!
//! The Solid design system defines about twenty values per theme ([`Solid`]). [`Solid::scheme`]
//! maps them onto the M3 roles that components read from [`ColorScheme`], so components never
//! see a Solid value directly. Every fill role has a paired `on_*` role for content drawn on it.
//!
//! | Solid | Role |
//! | --- | --- |
//! | ground | `surface`, `background`, `surface_container_lowest` |
//! | panel | `surface_container_low` |
//! | fill, fill-hover, fill-strong | `surface_container`, `_high`, `_highest` |
//! | ink, muted | `on_surface`, `on_surface_variant` |
//! | accent | `primary`, `secondary_container` (selected), `inverse_surface` (tooltips, toasts) |
//! | focus | `secondary` |
//! | signal | `tertiary` |
//! | danger | `error` |

use crate::appearance::{AccentColor, ColorTheme};
use crate::theme::RgbaToken;

const fn rgb(value: u32) -> RgbaToken {
    let [_, red, green, blue] = value.to_be_bytes();
    RgbaToken::from_rgb(red, green, blue)
}

const BLACK: RgbaToken = rgb(0x00_0000);
const WHITE: RgbaToken = rgb(0xFF_FFFF);

/// The Solid values that change with the theme and accent.
#[derive(Clone, Copy)]
struct Solid {
    ground: u32,
    lane: u32,
    panel: u32,
    fill: u32,
    fill_hover: u32,
    fill_strong: u32,
    muted: u32,
    ink: u32,
    accent: u32,
    accent_hover: u32,
    on_accent: u32,
    wave: u32,
    wave_quiet: u32,
    signal: u32,
    danger: u32,
    focus: u32,
}

const NEUTRAL_DARK: Solid = Solid {
    ground: 0x06_0606,
    lane: 0x0F_0F0F,
    panel: 0x11_1111,
    fill: 0x1C_1C1C,
    fill_hover: 0x28_2828,
    fill_strong: 0x38_3838,
    muted: 0xA6_A6A6,
    ink: 0xF4_F4F4,
    accent: 0xFF_FFFF,
    accent_hover: 0xD6_D6D6,
    on_accent: 0x0C_0C0C,
    wave: 0xB4_B4B4,
    wave_quiet: 0x62_6262,
    signal: 0xB4_B4B4,
    danger: 0xFF_9D92,
    focus: 0xFF_FFFF,
};

const NEUTRAL_LIGHT: Solid = Solid {
    ground: 0xFF_FFFF,
    lane: 0xF2_F2F2,
    panel: 0xF5_F5F5,
    fill: 0xE7_E7E7,
    fill_hover: 0xD9_D9D9,
    fill_strong: 0xC8_C8C8,
    muted: 0x56_5656,
    ink: 0x14_1414,
    accent: 0x14_1414,
    accent_hover: 0x3C_3C3C,
    on_accent: 0xFF_FFFF,
    wave: 0x6E_6E6E,
    wave_quiet: 0xB4_B4B4,
    signal: 0x6E_6E6E,
    danger: 0xB3_261E,
    focus: 0x14_1414,
};

const BLUE_DARK: Solid = Solid {
    ground: 0x15_191E,
    lane: 0x1D_2229,
    panel: 0x1E_232A,
    fill: 0x29_2F38,
    fill_hover: 0x35_3D48,
    fill_strong: 0x3F_4A58,
    muted: 0xA9_B0B9,
    ink: 0xF1_F3F5,
    accent: 0x8B_BEFF,
    accent_hover: 0x6A_A7F4,
    on_accent: 0x10_171F,
    wave: 0xC6_AD8B,
    wave_quiet: 0x78_664C,
    signal: 0xDD_AE6C,
    danger: 0xFF_9D92,
    focus: 0xFF_FFFF,
};

const PURPLE_DARK: Solid = Solid {
    ground: 0x1A_181E,
    lane: 0x23_2028,
    panel: 0x24_2129,
    fill: 0x30_2D37,
    fill_hover: 0x3E_3A47,
    fill_strong: 0x4B_4556,
    muted: 0xB0_ADB8,
    ink: 0xF3_F2F5,
    accent: 0xC7_A8FE,
    accent_hover: 0xB1_91EA,
    on_accent: 0x17_141E,
    wave: 0xAC_B790,
    wave_quiet: 0x65_6D50,
    signal: 0xAF_C177,
    danger: 0xFF_9D92,
    focus: 0xFF_FFFF,
};

const TEAL_DARK: Solid = Solid {
    ground: 0x13_1B1A,
    lane: 0x1A_2423,
    panel: 0x1B_2524,
    fill: 0x24_3231,
    fill_hover: 0x30_413F,
    fill_strong: 0x37_4E4C,
    muted: 0xA4_B3B1,
    ink: 0xF0_F4F3,
    accent: 0x43_D3CC,
    accent_hover: 0x1D_BCB5,
    on_accent: 0x0B_1918,
    wave: 0xD1_A3A9,
    wave_quiet: 0x81_5E63,
    signal: 0xEF_9CA9,
    danger: 0xFF_9D92,
    focus: 0xFF_FFFF,
};

const GREEN_DARK: Solid = Solid {
    ground: 0x15_1A16,
    lane: 0x1D_241E,
    panel: 0x1E_251F,
    fill: 0x28_312A,
    fill_hover: 0x35_4037,
    fill_strong: 0x3E_4D41,
    muted: 0xA8_B2AA,
    ink: 0xF1_F4F1,
    accent: 0x6B_D586,
    accent_hover: 0x53_BE70,
    on_accent: 0x10_1911,
    wave: 0xC6_A5C2,
    wave_quiet: 0x78_6075,
    signal: 0xDC_A0D6,
    danger: 0xFF_9D92,
    focus: 0xFF_FFFF,
};

const ORANGE_DARK: Solid = Solid {
    ground: 0x1D_1813,
    lane: 0x27_201B,
    panel: 0x28_211C,
    fill: 0x36_2D26,
    fill_hover: 0x45_3A31,
    fill_strong: 0x54_4539,
    muted: 0xB7_ADA5,
    ink: 0xF5_F2F0,
    accent: 0xFA_A453,
    accent_hover: 0xE2_8E3A,
    on_accent: 0x1D_140D,
    wave: 0x93_B6D2,
    wave_quiet: 0x52_6C81,
    signal: 0x7C_BFF2,
    danger: 0xFD_7468,
    focus: 0xFF_FFFF,
};

const PINK_DARK: Solid = Solid {
    ground: 0x1D_1719,
    lane: 0x27_1F22,
    panel: 0x28_2023,
    fill: 0x36_2B30,
    fill_hover: 0x46_383E,
    fill_strong: 0x55_434A,
    muted: 0xB8_ABB0,
    ink: 0xF5_F2F3,
    accent: 0xFA_96C3,
    accent_hover: 0xE2_81AD,
    on_accent: 0x1D_1217,
    wave: 0x8E_BDAD,
    wave_quiet: 0x4E_7266,
    signal: 0x6E_CCB0,
    danger: 0xFD_7468,
    focus: 0xFF_FFFF,
};

/// Resolved M3 system color roles (`--md-sys-color-*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorScheme {
    /// Timeline hover cursor, distinct from the committed playhead.
    pub preview_axis: RgbaToken,
    /// Background of an empty timeline lane and of recessed areas such as log output.
    pub lane: RgbaToken,
    /// Audio waveform of a clip with speech or picture sound.
    pub wave: RgbaToken,
    /// Audio waveform that should recede, such as music under speech.
    pub wave_quiet: RgbaToken,
    /// Fill, track and text of a progress bar that sits inside a button.
    pub progress: RgbaToken,
    pub progress_track: RgbaToken,
    pub on_progress: RgbaToken,
    /// Backing for labels and controls drawn over footage. The same in both themes.
    pub media_scrim: RgbaToken,
    pub on_media_scrim: RgbaToken,
    /// `primary` under the pointer.
    pub primary_hover: RgbaToken,
    color_theme: ColorTheme,
    pub primary: RgbaToken,
    pub on_primary: RgbaToken,
    pub primary_container: RgbaToken,
    pub on_primary_container: RgbaToken,
    pub secondary: RgbaToken,
    pub on_secondary: RgbaToken,
    pub secondary_container: RgbaToken,
    pub on_secondary_container: RgbaToken,
    pub tertiary: RgbaToken,
    pub on_tertiary: RgbaToken,
    pub tertiary_container: RgbaToken,
    pub on_tertiary_container: RgbaToken,
    pub error: RgbaToken,
    pub on_error: RgbaToken,
    pub error_container: RgbaToken,
    pub on_error_container: RgbaToken,
    pub background: RgbaToken,
    pub on_background: RgbaToken,
    pub surface: RgbaToken,
    pub surface_dim: RgbaToken,
    pub surface_bright: RgbaToken,
    pub surface_container_lowest: RgbaToken,
    pub surface_container_low: RgbaToken,
    pub surface_container: RgbaToken,
    pub surface_container_high: RgbaToken,
    pub surface_container_highest: RgbaToken,
    pub on_surface: RgbaToken,
    pub surface_variant: RgbaToken,
    pub on_surface_variant: RgbaToken,
    pub inverse_surface: RgbaToken,
    pub inverse_on_surface: RgbaToken,
    pub inverse_primary: RgbaToken,
    pub outline: RgbaToken,
    pub outline_variant: RgbaToken,
    pub surface_tint: RgbaToken,
    pub shadow: RgbaToken,
    pub scrim: RgbaToken,
    /// Fully transparent black, for containers that have no fill (text buttons, standard icon
    /// buttons). State layers composite onto it as pure content color.
    pub transparent: RgbaToken,
}

impl ColorScheme {
    /// Returns the user-facing theme this scheme was built for.
    #[must_use]
    pub const fn color_theme(&self) -> ColorTheme {
        self.color_theme
    }

    #[must_use]
    pub const fn is_dark(&self) -> bool {
        matches!(self.color_theme, ColorTheme::Dark)
    }
}

impl Solid {
    const fn scheme(self, color_theme: ColorTheme) -> ColorScheme {
        ColorScheme {
            preview_axis: rgb(self.muted),
            lane: rgb(self.lane),
            wave: rgb(self.wave),
            wave_quiet: rgb(self.wave_quiet),
            progress: rgb(0x6E_6E6E),
            progress_track: rgb(0x38_3838),
            on_progress: WHITE,
            media_scrim: rgb(0x0C_0D10).with_alpha(0.88),
            on_media_scrim: WHITE,
            primary_hover: rgb(self.accent_hover),
            color_theme,
            primary: rgb(self.accent),
            on_primary: rgb(self.on_accent),
            primary_container: rgb(self.fill_strong),
            on_primary_container: rgb(self.ink),
            secondary: rgb(self.focus),
            on_secondary: rgb(self.on_accent),
            secondary_container: rgb(self.accent),
            on_secondary_container: rgb(self.on_accent),
            tertiary: rgb(self.signal),
            on_tertiary: rgb(self.on_accent),
            tertiary_container: rgb(self.fill_strong),
            on_tertiary_container: rgb(self.ink),
            error: rgb(self.danger),
            on_error: rgb(self.on_accent),
            error_container: rgb(self.fill),
            on_error_container: rgb(self.danger),
            background: rgb(self.ground),
            on_background: rgb(self.ink),
            surface: rgb(self.ground),
            surface_dim: rgb(self.ground),
            surface_bright: rgb(self.panel),
            surface_container_lowest: rgb(self.ground),
            surface_container_low: rgb(self.panel),
            surface_container: rgb(self.fill),
            surface_container_high: rgb(self.fill_hover),
            surface_container_highest: rgb(self.fill_strong),
            on_surface: rgb(self.ink),
            surface_variant: rgb(self.fill),
            on_surface_variant: rgb(self.muted),
            inverse_surface: rgb(self.accent),
            inverse_on_surface: rgb(self.on_accent),
            inverse_primary: rgb(self.on_accent),
            outline: rgb(self.muted),
            outline_variant: rgb(self.fill_strong),
            surface_tint: rgb(self.accent),
            shadow: BLACK.with_alpha(match color_theme {
                ColorTheme::Dark => 0.30,
                ColorTheme::Light => 0.18,
            }),
            scrim: BLACK,
            transparent: BLACK.with_alpha(0.0),
        }
    }
}

pub static LIGHT: ColorScheme = NEUTRAL_LIGHT.scheme(ColorTheme::Light);
pub static DARK: ColorScheme = NEUTRAL_DARK.scheme(ColorTheme::Dark);

/// Dark palettes for the accent presets after Neutral, in [`AccentColor::PRESETS`] order.
const DARK_ACCENTS: [Solid; AccentColor::PRESETS.len() - 1] = [
    PURPLE_DARK,
    BLUE_DARK,
    TEAL_DARK,
    GREEN_DARK,
    ORANGE_DARK,
    PINK_DARK,
];

/// Returns the neutral color scheme for a user-selected theme.
#[must_use]
pub fn scheme(color_theme: ColorTheme) -> &'static ColorScheme {
    match color_theme {
        ColorTheme::Dark => &DARK,
        ColorTheme::Light => &LIGHT,
    }
}

/// Preset previews are immutable and generated once, rather than on every UI frame.
#[must_use]
pub fn accent_preset_schemes(
    theme: ColorTheme,
) -> &'static [ColorScheme; AccentColor::PRESETS.len()] {
    use std::sync::LazyLock;
    static LIGHT_PRESETS: LazyLock<[ColorScheme; AccentColor::PRESETS.len()]> =
        LazyLock::new(|| {
            AccentColor::PRESETS.map(|(_, accent)| scheme_from_accent(ColorTheme::Light, accent))
        });
    static DARK_PRESETS: LazyLock<[ColorScheme; AccentColor::PRESETS.len()]> =
        LazyLock::new(|| {
            AccentColor::PRESETS.map(|(_, accent)| scheme_from_accent(ColorTheme::Dark, accent))
        });
    match theme {
        ColorTheme::Light => &LIGHT_PRESETS,
        ColorTheme::Dark => &DARK_PRESETS,
    }
}

/// Resolves the scheme for an accent.
///
/// Presets use their designed dark palettes. Everything else, including presets in the light
/// theme, keeps the neutral surfaces and takes a legible accent generated from the seed.
#[must_use]
pub fn scheme_from_accent(color_theme: ColorTheme, accent: AccentColor) -> ColorScheme {
    use material_colors::{
        color::Rgb,
        hct::Hct,
        scheme::{Scheme, variant::SchemeTonalSpot},
    };
    match AccentColor::PRESETS
        .iter()
        .position(|(_, preset)| *preset == accent)
    {
        Some(0) => return *scheme(color_theme),
        Some(index) if color_theme == ColorTheme::Dark => {
            return DARK_ACCENTS[index - 1].scheme(color_theme);
        }
        _ => {}
    }
    let generated = Scheme::from(
        SchemeTonalSpot::new(
            Hct::new(Rgb::from_u32(accent.argb())),
            color_theme == ColorTheme::Dark,
            Some(0.0),
        )
        .scheme,
    );
    let token = |value: Rgb| RgbaToken::from_rgb(value.red, value.green, value.blue);
    let accent = token(generated.primary);
    let on_accent = token(generated.on_primary);
    let neutral = scheme(color_theme);
    ColorScheme {
        primary: accent,
        on_primary: on_accent,
        primary_hover: super::state::state_layer(accent, on_accent, 0.16),
        secondary_container: accent,
        on_secondary_container: on_accent,
        inverse_surface: accent,
        inverse_on_surface: on_accent,
        inverse_primary: on_accent,
        surface_tint: accent,
        ..*neutral
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::float_cmp,
        reason = "Color tests compare exact 8-bit channel conversions."
    )]
    #![expect(
        clippy::suboptimal_flops,
        reason = "Contrast helpers mirror the canonical WCAG formulas for auditability."
    )]

    use super::*;

    fn relative_luminance(token: RgbaToken) -> f32 {
        fn linear(channel: f32) -> f32 {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        }

        0.2126 * linear(token.red) + 0.7152 * linear(token.green) + 0.0722 * linear(token.blue)
    }

    fn contrast_ratio(foreground: RgbaToken, background: RgbaToken) -> f32 {
        let foreground = relative_luminance(foreground);
        let background = relative_luminance(background);
        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05)
    }

    #[test]
    fn custom_accents_keep_content_legible_in_both_themes() {
        for hex in [
            "#000000", "#FF0000", "#00FF00", "#0000FF", "#00FFFF", "#FF00FF", "#FFFF00", "#808080",
            "#006A60",
        ] {
            for theme in ColorTheme::ALL {
                let custom = scheme_from_accent(theme, AccentColor::from_hex(hex).unwrap());
                assert_eq!(custom.color_theme(), theme);
                for (foreground, background) in [
                    (custom.on_primary, custom.primary),
                    (custom.on_primary_container, custom.primary_container),
                    (custom.on_secondary, custom.secondary),
                    (custom.on_secondary_container, custom.secondary_container),
                    (custom.on_tertiary, custom.tertiary),
                    (custom.on_tertiary_container, custom.tertiary_container),
                    (custom.on_surface, custom.surface),
                    (custom.on_surface_variant, custom.surface_container_high),
                    (custom.on_error, custom.error),
                ] {
                    assert!(
                        contrast_ratio(foreground, background) >= 4.5,
                        "{hex} {theme:?}"
                    );
                }
                assert_ne!(custom.primary, scheme(theme).primary);
            }
        }
    }

    #[test]
    fn neutral_accent_preserves_the_baseline() {
        for theme in ColorTheme::ALL {
            assert_eq!(
                scheme_from_accent(theme, AccentColor::PRESETS[0].1),
                *scheme(theme)
            );
        }
    }

    #[test]
    fn preset_accents_use_their_designed_dark_palettes() {
        let blue = AccentColor::PRESETS
            .iter()
            .position(|(name, _)| *name == "Blue")
            .unwrap();
        let dark = accent_preset_schemes(ColorTheme::Dark)[blue];
        assert_eq!(dark.surface, rgb(0x15_191E));
        assert_eq!(dark.primary, rgb(0x8B_BEFF));
        // Light has no designed accent palettes, so only the accent itself changes.
        let light = accent_preset_schemes(ColorTheme::Light)[blue];
        assert_eq!(light.surface, LIGHT.surface);
        assert_ne!(light.primary, LIGHT.primary);
    }

    #[test]
    fn schemes_report_their_theme() {
        for color_theme in ColorTheme::ALL {
            assert_eq!(scheme(color_theme).color_theme(), color_theme);
        }
        assert!(DARK.is_dark());
        assert!(!LIGHT.is_dark());
    }

    #[test]
    fn baseline_key_roles_match_the_design_system() {
        assert_eq!(LIGHT.primary, rgb(0x14_1414));
        assert_eq!(LIGHT.surface, WHITE);
        assert_eq!(DARK.primary, WHITE);
        assert_eq!(DARK.surface, rgb(0x06_0606));
        assert_eq!(DARK.surface_container_highest, rgb(0x38_3838));
    }

    #[test]
    fn content_roles_meet_wcag_aa_on_their_paired_containers() {
        for s in ColorTheme::ALL
            .iter()
            .flat_map(|theme| accent_preset_schemes(*theme))
        {
            let color_theme = s.color_theme();
            let pairs = [
                ("on_primary", s.on_primary, s.primary),
                (
                    "on_primary_container",
                    s.on_primary_container,
                    s.primary_container,
                ),
                ("on_secondary", s.on_secondary, s.secondary),
                (
                    "on_secondary_container",
                    s.on_secondary_container,
                    s.secondary_container,
                ),
                ("on_tertiary", s.on_tertiary, s.tertiary),
                (
                    "on_tertiary_container",
                    s.on_tertiary_container,
                    s.tertiary_container,
                ),
                ("on_error", s.on_error, s.error),
                (
                    "on_error_container",
                    s.on_error_container,
                    s.error_container,
                ),
                ("on_surface", s.on_surface, s.surface),
                (
                    "on_surface_variant",
                    s.on_surface_variant,
                    s.surface_container_high,
                ),
                (
                    "inverse_on_surface",
                    s.inverse_on_surface,
                    s.inverse_surface,
                ),
            ];
            for (name, content, container) in pairs {
                let ratio = contrast_ratio(content, container);
                assert!(
                    ratio >= 4.5,
                    "{color_theme:?} {name} contrast was {ratio:.2}:1"
                );
            }
        }
    }

    #[test]
    fn surface_containers_step_away_from_the_surface_in_order() {
        for color_theme in ColorTheme::ALL {
            let s = scheme(color_theme);
            let steps = [
                s.surface_container_lowest,
                s.surface_container_low,
                s.surface_container,
                s.surface_container_high,
                s.surface_container_highest,
            ]
            .map(relative_luminance);
            let ordered = steps.windows(2).all(|pair| {
                if s.is_dark() {
                    pair[0] < pair[1]
                } else {
                    pair[0] > pair[1]
                }
            });
            assert!(
                ordered,
                "{color_theme:?} surface containers are out of order"
            );
        }
    }

    #[test]
    fn transparent_role_has_no_alpha() {
        for color_theme in ColorTheme::ALL {
            assert_eq!(scheme(color_theme).transparent.alpha, 0.0);
        }
    }
}
