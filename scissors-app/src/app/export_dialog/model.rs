//! Pure state for the export dialog: options, labels, output geometry and the size estimate.
//! Rendering lives in `mod.rs`.

use super::super::settings_panel::is_lossless_audio_codec;
use crate::file_queue::{FileItem, FileStatus};
use crate::numeric::{rounded_f64_to_u32, u32_to_f32, usize_to_f32};
use crate::preview::parse_time_to_seconds;
use crate::settings::{
    AudioQualityRange, ConversionConfig, DEFAULT_VIDEO_BITRATE, ProcessingMode, SourceMetadata,
    audio_codec_supports_vbr, audio_quality_range, container_supports_audio, is_gif_container,
    is_hardware_video_codec, is_video_preset_allowed,
};

/// The containers the Format menu always offers, with their names.
pub(super) const EXPORT_FORMATS: [(&str, &str); 4] = [
    ("mp4", "MP4"),
    ("webm", "WebM"),
    ("mov", "MOV"),
    ("gif", "GIF"),
];

pub(super) const RESOLUTION_OPTIONS: [(&str, &str); 5] = [
    ("original", "Original"),
    ("1080p", "1080p"),
    ("720p", "720p"),
    ("480p", "480p"),
    ("custom", "Custom"),
];
/// Frame rates offered in the dialog. GIFs get lower rates; both lists are subsets of the
/// rates `apply_fps` accepts for the container.
pub(super) const VIDEO_FPS_OPTIONS: [&str; 4] = ["original", "24", "30", "60"];
pub(super) const GIF_FPS_OPTIONS: [&str; 5] = ["original", "10", "15", "24", "30"];
pub(super) const SCALING_OPTIONS: [(&str, &str); 4] = [
    ("bicubic", "Bicubic"),
    ("lanczos", "Lanczos"),
    ("bilinear", "Bilinear"),
    ("nearest", "Nearest"),
];
pub(super) const GIF_COLOR_OPTIONS: [u16; 4] = [32, 64, 128, 256];
pub(super) const GIF_DITHER_OPTIONS: [(&str, &str); 4] = [
    ("sierra2_4a", "Sierra"),
    ("floyd_steinberg", "Floyd-Steinberg"),
    ("bayer", "Bayer"),
    ("none", "None"),
];
pub(super) const SPEED_PRESETS: [(&str, &str); 9] = [
    ("ultrafast", "Ultrafast"),
    ("superfast", "Superfast"),
    ("veryfast", "Very fast"),
    ("faster", "Faster"),
    ("fast", "Fast"),
    ("medium", "Medium"),
    ("slow", "Slow"),
    ("slower", "Slower"),
    ("veryslow", "Very slow"),
];
/// Custom dimensions must be even (4:2:0 chroma) and at least this large.
const MIN_CUSTOM_DIMENSION: u32 = 16;
pub(super) const MIN_BITRATE_MBPS: u32 = 1;
pub(super) const MAX_BITRATE_MBPS: u32 = 50;

pub(super) const fn fps_options(container: &str) -> &'static [&'static str] {
    if is_gif_container(container) {
        &GIF_FPS_OPTIONS
    } else {
        &VIDEO_FPS_OPTIONS
    }
}

pub(super) fn fps_option_label(fps: &str, source_fps: Option<f64>) -> String {
    if fps == "original" {
        source_fps.map_or_else(
            || "Source".to_string(),
            |rate| format!("Source, {} fps", format_rate(rate)),
        )
    } else {
        format!("{fps} fps")
    }
}

/// `30`, `29.97`, `23.976`: whole rates without decimals, others to at most three places.
pub(super) fn format_rate(rate: f64) -> String {
    if (rate - rate.round()).abs() < 0.005 {
        format!("{rate:.0}")
    } else {
        let text = format!("{rate:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub(super) fn output_fps(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> Option<f64> {
    if config.fps == "original" {
        metadata.and_then(|metadata| metadata.frame_rate)
    } else {
        config.fps.parse().ok()
    }
}

/// Source frame size after rotation and crop, the frame the resolution setting scales.
pub(super) fn source_dimensions(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> Option<(u32, u32)> {
    let metadata = metadata?;
    let (mut width, mut height) = (metadata.width?, metadata.height?);
    if width == 0 || height == 0 {
        return None;
    }
    if matches!(config.rotation.as_str(), "90" | "270") {
        std::mem::swap(&mut width, &mut height);
    }
    if let Some(crop) = config.crop.as_ref().filter(|crop| crop.enabled) {
        width = crop.width.max(1);
        height = crop.height.max(1);
    }
    Some((width, height))
}

pub(super) fn parse_dimension(value: Option<&str>) -> Option<u32> {
    value
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|value| *value > 0)
}

/// Scales `other` so `changed / other` keeps the source aspect, rounded to an even number the way
/// a `-2` scale argument does.
pub(super) fn scaled_even(changed: u32, from: u32, other: u32) -> u32 {
    if from == 0 {
        return other;
    }
    let scaled = f64::from(other) * f64::from(changed) / f64::from(from);
    (rounded_f64_to_u32(scaled / 2.0) * 2).max(2)
}

/// The exported frame size, if it is known.
pub(super) fn output_dimensions(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> Option<(u32, u32)> {
    let source = source_dimensions(config, metadata);
    match config.resolution.as_str() {
        "custom" => {
            let width = parse_dimension(config.custom_width.as_deref());
            let height = parse_dimension(config.custom_height.as_deref());
            match (width, height, source) {
                (Some(width), Some(height), _) => Some((width, height)),
                (Some(width), None, Some((sw, sh))) => Some((width, scaled_even(width, sw, sh))),
                (None, Some(height), Some((sw, sh))) => Some((scaled_even(height, sh, sw), height)),
                (None, None, source) => source,
                _ => None,
            }
        }
        "1080p" | "720p" | "480p" => {
            let height = config.resolution.trim_end_matches('p').parse().ok()?;
            let (sw, sh) = source?;
            Some((scaled_even(height, sh, sw), height))
        }
        _ => source,
    }
}

/// Why the custom size can't be exported, if it can't.
pub(super) fn custom_dimensions_error(config: &ConversionConfig) -> Option<&'static str> {
    if config.resolution != "custom" {
        return None;
    }
    let width = parse_dimension(config.custom_width.as_deref());
    let height = parse_dimension(config.custom_height.as_deref());
    if width.is_none() && height.is_none() {
        return Some("Enter a width or height");
    }
    let invalid = |value: Option<u32>| {
        value.is_some_and(|value| value < MIN_CUSTOM_DIMENSION || value % 2 != 0)
    };
    (invalid(width) || invalid(height)).then_some("Use even numbers, 16 or more")
}

/// What the quality slider edits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QualityTarget {
    /// Software encoders: constant rate factor, 0 (lossless) to 51.
    Crf,
    /// Hardware encoders: encoder quality, 1 to 100.
    Quality,
    /// Target bitrate in Mb/s.
    Bitrate,
}

pub(super) fn bitrate_mbps(config: &ConversionConfig) -> u32 {
    let kbps = config
        .video_bitrate
        .parse::<u32>()
        .or_else(|_| DEFAULT_VIDEO_BITRATE.parse())
        .unwrap_or(5_000);
    ((kbps + 500) / 1_000).clamp(MIN_BITRATE_MBPS, MAX_BITRATE_MBPS)
}

/// What the quality slider shows. Its position always runs from smaller file to higher quality,
/// so CRF, where a lower number is better, is flipped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct QualityControl {
    pub(super) target: QualityTarget,
    pub(super) label: &'static str,
    pub(super) position: u32,
    pub(super) min: u32,
    pub(super) max: u32,
    pub(super) value: String,
    pub(super) hint: Option<&'static str>,
    /// MPEG-2 only encodes at a target bitrate, so it hides the mode choice.
    pub(super) mode_selectable: bool,
}

/// The highest CRF the slider offers.
pub(super) const MAX_CRF: u32 = 51;

const QUALITY_CLEAN: &str = "Looks clean at normal viewing size";
const QUALITY_LARGE: &str = "Hard to tell from the original, large file";
const QUALITY_SMALL: &str = "Visible loss, small file";

/// `None` for encoders that have no quality setting.
pub(super) fn quality_control(config: &ConversionConfig) -> Option<QualityControl> {
    if is_gif_container(&config.container) || config.video_codec == "prores" {
        return None;
    }
    let mode_selectable = config.video_codec != "mpeg2video";
    if config.video_bitrate_mode == "bitrate" || !mode_selectable {
        let position = bitrate_mbps(config);
        return Some(QualityControl {
            target: QualityTarget::Bitrate,
            label: "Bitrate",
            position,
            min: MIN_BITRATE_MBPS,
            max: MAX_BITRATE_MBPS,
            value: format!("{position} Mbps"),
            hint: None,
            mode_selectable,
        });
    }
    if is_hardware_video_codec(&config.video_codec) {
        return Some(QualityControl {
            target: QualityTarget::Quality,
            label: "Level",
            position: config.quality,
            min: 1,
            max: 100,
            value: config.quality.to_string(),
            hint: Some(match config.quality {
                76.. => QUALITY_LARGE,
                40..=75 => QUALITY_CLEAN,
                _ => QUALITY_SMALL,
            }),
            mode_selectable,
        });
    }
    let crf = u32::from(config.crf).min(MAX_CRF);
    // The CRF where each encoder starts to look clean.
    let clean = match config.video_codec.as_str() {
        "libx265" => 22,
        "vp9" => 31,
        "libsvtav1" => 30,
        _ => 18,
    };
    Some(QualityControl {
        target: QualityTarget::Crf,
        label: "Level",
        position: MAX_CRF - crf,
        min: 0,
        max: MAX_CRF,
        value: format!("CRF {crf}"),
        hint: Some(if crf + 4 < clean {
            QUALITY_LARGE
        } else if crf > clean + 6 {
            QUALITY_SMALL
        } else {
            QUALITY_CLEAN
        }),
        mode_selectable,
    })
}

/// How an encoder is written in the dialog: `H.264, NVIDIA`.
pub(super) fn encoder_name(codec: &str) -> String {
    match codec {
        "libx264" => "H.264",
        "libx265" => "H.265",
        "libsvtav1" => "AV1",
        "vp9" => "VP9",
        "prores" => "ProRes",
        "mpeg2video" => "MPEG-2",
        "gif" => "GIF",
        "h264_videotoolbox" => "H.264, Apple",
        "hevc_videotoolbox" => "H.265, Apple",
        "h264_nvenc" => "H.264, NVIDIA",
        "hevc_nvenc" => "H.265, NVIDIA",
        "av1_nvenc" => "AV1, NVIDIA",
        codec => return codec.to_uppercase(),
    }
    .to_string()
}

pub(super) fn pixel_format_label(id: &str) -> &'static str {
    match id {
        "yuv420p" => "8-bit 4:2:0",
        "yuv422p" => "8-bit 4:2:2",
        "yuv444p" => "8-bit 4:4:4",
        "yuv420p10le" => "10-bit 4:2:0",
        "yuv422p10le" => "10-bit 4:2:2",
        "yuv444p10le" => "10-bit 4:4:4",
        _ => "Automatic",
    }
}

/// One line summing up the advanced section: `H.264, medium`.
pub(super) fn advanced_summary(config: &ConversionConfig) -> String {
    let encoder = encoder_name(&config.video_codec);
    if is_gif_container(&config.container) {
        return format!("GIF, {} colors", config.gif_colors);
    }
    speed_presets(&config.video_codec)
        .into_iter()
        .find(|(preset, _)| *preset == config.preset)
        .map_or_else(
            || encoder.clone(),
            |(preset, label)| {
                let speed = native_speed_preset(&config.video_codec, preset)
                    .unwrap_or_else(|| label.to_lowercase());
                format!("{encoder}, {speed}")
            },
        )
}

/// A warning about settings that make the file larger without making it better.
pub(super) fn settings_note(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> Option<String> {
    if let (Some((width, height)), Some((source_width, source_height))) = (
        output_dimensions(config, metadata),
        source_dimensions(config, metadata),
    ) && width > source_width
        && height > source_height
    {
        return Some(format!(
            "This is larger than your {source_width} × {source_height} footage, so it adds size \
             but no detail."
        ));
    }
    let source = metadata.and_then(|metadata| metadata.frame_rate)?;
    (output_fps(config, metadata)? > source + 0.01).then(|| {
        format!(
            "Your footage has {} fps, so a higher rate repeats frames.",
            format_rate(source)
        )
    })
}

/// Encoding speed presets the codec accepts, slowest last. Empty when it has no presets.
pub(super) fn speed_presets(codec: &str) -> Vec<(&'static str, &'static str)> {
    if codec == "mpeg2video"
        || codec == "gif"
        || codec == "prores"
        || crate::settings::is_videotoolbox_video_codec(codec)
    {
        return Vec::new();
    }
    SPEED_PRESETS
        .into_iter()
        .filter(|(preset, _)| is_video_preset_allowed(codec, preset))
        .collect()
}

/// The encoder's own name for a speed preset when Scissors' label hides it. SVT-AV1 takes
/// numbered presets, which its users know better than the x264-style names.
pub(super) fn native_speed_preset(codec: &str, preset: &str) -> Option<String> {
    scissors_core::utils::is_svt_av1_codec(codec).then(|| {
        format!(
            "preset {}",
            scissors_core::utils::map_svt_av1_preset(preset)
        )
    })
}

/// Switches the output format. Moving to GIF from full-size, source-rate video picks a smaller
/// size and rate, since full-size GIFs are huge. Frame rates the new format doesn't offer fall
/// back to the source rate.
pub(super) fn apply_export_format(config: &mut ConversionConfig, container: &str) -> bool {
    let before = config.clone();
    let to_gif = is_gif_container(container) && !is_gif_container(&config.container);
    crate::settings::apply_output_container(config, container);
    if to_gif {
        if config.resolution == "original" {
            config.resolution = "480p".to_string();
        }
        if config.fps == "original" {
            config.fps = "15".to_string();
        }
    }
    if !fps_options(&config.container).contains(&config.fps.as_str()) {
        config.fps = "original".to_string();
    }
    before != *config
}

/// Length of the exported media in seconds: the trimmed range minus any cuts.
pub(super) fn output_duration_seconds(config: &ConversionConfig, source_duration: f64) -> f64 {
    let bound = |value: Option<&String>| {
        value
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(parse_time_to_seconds)
    };
    let start = bound(config.start_time.as_ref())
        .unwrap_or(0.0)
        .clamp(0.0, source_duration);
    let end = bound(config.end_time.as_ref())
        .unwrap_or(source_duration)
        .clamp(start, source_duration);
    let removed: f64 = config
        .cut_segments
        .iter()
        .map(|cut| {
            let cut_start = parse_time_to_seconds(&cut.start_time).max(start);
            let cut_end = parse_time_to_seconds(&cut.end_time).min(end);
            (cut_end - cut_start).max(0.0)
        })
        .sum();
    (end - start - removed).max(0.0)
}

/// Whether the export carries an audio stream.
pub(super) fn exports_audio(config: &ConversionConfig, metadata: Option<&SourceMetadata>) -> bool {
    container_supports_audio(&config.container)
        && metadata.is_none_or(|metadata| {
            (!metadata.audio_tracks.is_empty() && !config.selected_audio_tracks.is_empty())
                || config
                    .external_audio_tracks
                    .iter()
                    .any(|track| !track.muted)
        })
}

pub(super) const AUDIO_CHANNEL_OPTIONS: [(&str, &str); 3] = [
    ("original", "Original"),
    ("stereo", "Stereo"),
    ("mono", "Mono"),
];
const MIN_AUDIO_BITRATE_KBPS: u32 = 32;
/// The only rates the MP2 encoder accepts, in kb/s.
const MP2_BITRATES: [&str; 10] = [
    "64", "96", "112", "128", "160", "192", "224", "256", "320", "384",
];

pub(super) fn audio_codec_label(codec: &str) -> &'static str {
    match codec {
        "aac" => "AAC",
        "libfdk_aac" => "AAC, Fraunhofer",
        "ac3" => "AC-3",
        "libopus" => "Opus",
        "mp3" => "MP3",
        "alac" => "ALAC",
        "flac" => "FLAC",
        "pcm_s16le" => "PCM",
        "pcm_bluray" => "PCM, Blu-ray",
        "mp2" => "MP2",
        _ => "Other codec",
    }
}

const fn max_audio_bitrate(codec: &str) -> u32 {
    match codec.as_bytes() {
        b"libopus" => 512,
        b"mp3" => 320,
        b"mp2" => 384,
        _ => 640,
    }
}

/// Whether the audio is encoded at a target bitrate, the only mode some codecs offer.
pub(super) fn uses_audio_bitrate(config: &ConversionConfig) -> bool {
    let vbr = config.audio_bitrate_mode == "vbr" && audio_codec_supports_vbr(&config.audio_codec);
    !(is_lossless_audio_codec(&config.audio_codec) || vbr)
}

/// Why the target audio bitrate can't be exported, if it can't.
pub(super) fn audio_bitrate_error(config: &ConversionConfig) -> Option<String> {
    if !container_supports_audio(&config.container) || !uses_audio_bitrate(config) {
        return None;
    }
    if config.audio_codec == "mp2" {
        return (!MP2_BITRATES.contains(&config.audio_bitrate.as_str()))
            .then(|| "Choose a bitrate MP2 can use".to_string());
    }
    let max = max_audio_bitrate(&config.audio_codec);
    let in_range = config
        .audio_bitrate
        .parse::<u32>()
        .is_ok_and(|kbps| (MIN_AUDIO_BITRATE_KBPS..=max).contains(&kbps));
    (!in_range).then(|| format!("Choose a bitrate from {MIN_AUDIO_BITRATE_KBPS} to {max} kbps"))
}

/// Typical stereo bitrate of a VBR quality level, in kb/s.
fn vbr_kbps(codec: &str, quality: u32) -> Option<u32> {
    let table: &[u32] = match codec {
        // LAME -V0 (best) to -V9.
        "mp3" => &[245, 225, 190, 175, 165, 130, 115, 100, 85, 65],
        // FDK VBR modes 1 to 5.
        "libfdk_aac" => &[0, 56, 72, 112, 144, 224],
        _ => return None,
    };
    table.get(quality as usize).copied()
}

/// The codec's VBR quality range and the configured level, clamped into it.
fn audio_vbr_quality(config: &ConversionConfig) -> Option<(AudioQualityRange, u32)> {
    let range = audio_quality_range(&config.audio_codec)?;
    let quality = config
        .audio_quality
        .trim()
        .parse::<u32>()
        .unwrap_or(range.default_value)
        .clamp(range.min, range.max);
    Some((range, quality))
}

fn vbr_estimate_kbps(config: &ConversionConfig) -> Option<u32> {
    let (_, quality) = audio_vbr_quality(config)?;
    vbr_kbps(&config.audio_codec, quality)
}

/// One entry of the audio Bitrate menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum AudioRate {
    /// A steady bitrate in kb/s.
    Target(String),
    /// A variable bitrate at one of the codec's quality levels.
    Variable(u32),
}

const AUDIO_BITRATES: [&str; 7] = ["64", "96", "128", "192", "256", "320", "384"];

/// The Bitrate menu: the usual rates the codec takes, the configured one if it is another, then
/// the codec's variable levels from smallest to best. The flag marks the current choice.
pub(super) fn audio_rate_options(config: &ConversionConfig) -> Vec<(AudioRate, String, bool)> {
    let codec = config.audio_codec.as_str();
    let steady = uses_audio_bitrate(config);
    let mut rates: Vec<&str> = if codec == "mp2" {
        MP2_BITRATES.to_vec()
    } else {
        let max = max_audio_bitrate(codec);
        AUDIO_BITRATES
            .into_iter()
            .filter(|rate| rate.parse::<u32>().is_ok_and(|rate| rate <= max))
            .collect()
    };
    if steady && audio_bitrate_error(config).is_none() && !rates.contains(&&*config.audio_bitrate) {
        rates.push(&config.audio_bitrate);
        rates.sort_by_key(|rate| rate.parse::<u32>().unwrap_or(0));
    }
    let mut options: Vec<_> = rates
        .into_iter()
        .map(|rate| {
            (
                AudioRate::Target(rate.to_string()),
                format!("{rate} kbps"),
                steady && config.audio_bitrate == rate,
            )
        })
        .collect();
    if audio_codec_supports_vbr(codec)
        && let Some((range, current)) = audio_vbr_quality(config)
    {
        let mut levels: Vec<u32> = (range.min..=range.max).collect();
        if range.lower_is_better {
            levels.reverse();
        }
        options.extend(levels.into_iter().map(|level| {
            (
                AudioRate::Variable(level),
                vbr_kbps(codec, level).map_or_else(
                    || format!("Variable, level {level}"),
                    |kbps| format!("Variable, about {kbps} kbps"),
                ),
                !steady && level == current,
            )
        }));
    }
    options
}

/// `AAC, 256 kbps`, or `None` when the file has no sound.
pub(super) fn sound_summary(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> String {
    if !exports_audio(config, metadata) {
        return "None".to_string();
    }
    let codec = audio_codec_label(&config.audio_codec);
    if is_lossless_audio_codec(&config.audio_codec) {
        format!("{codec}, lossless")
    } else if uses_audio_bitrate(config) {
        format!("{codec}, {} kbps", config.audio_bitrate)
    } else {
        vbr_estimate_kbps(config).map_or_else(
            || format!("{codec}, variable"),
            |kbps| format!("{codec}, about {kbps} kbps"),
        )
    }
}

/// One line summing up the audio section: `Stereo, AAC, 256 kbps`.
pub(super) fn audio_section_summary(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
) -> String {
    if !exports_audio(config, metadata) {
        return "No sound".to_string();
    }
    let channels = AUDIO_CHANNEL_OPTIONS
        .iter()
        .find(|(id, _)| *id == config.audio_channels)
        .map_or("Original", |(_, label)| label);
    format!("{channels}, {}", sound_summary(config, metadata))
}

fn audio_kbps(config: &ConversionConfig) -> f64 {
    let mono = config.audio_channels == "mono";
    match config.audio_codec.as_str() {
        codec if codec.starts_with("pcm") => {
            if mono {
                768.0
            } else {
                1_536.0
            }
        }
        "flac" | "alac" => {
            if mono {
                450.0
            } else {
                900.0
            }
        }
        _ if !uses_audio_bitrate(config) => vbr_estimate_kbps(config).map_or(192.0, f64::from),
        _ => config.audio_bitrate.parse().unwrap_or(192.0),
    }
}

/// Relative bitrate needed for the same quality, against H.264.
fn codec_efficiency(codec: &str) -> f64 {
    match codec {
        "libx265" | "hevc_nvenc" | "hevc_videotoolbox" => 0.6,
        "libsvtav1" | "av1_nvenc" => 0.5,
        "vp9" => 0.65,
        "mpeg2video" => 2.0,
        _ => 1.0,
    }
}

/// A rough output size in bytes. Constant-quality output depends on content, so this models a
/// typical screen recording: about 8 Mb/s for 1080p30 H.264 at CRF 23, halving every 6 CRF.
pub(super) fn estimate_size_bytes(
    config: &ConversionConfig,
    metadata: Option<&SourceMetadata>,
    duration: f64,
) -> Option<f64> {
    if duration <= 0.0 {
        return None;
    }
    let audio = if exports_audio(config, metadata) {
        audio_kbps(config)
    } else {
        0.0
    };
    if config.processing_mode == ProcessingMode::Copy {
        let video = metadata.and_then(|metadata| metadata.video_bitrate_kbps)?;
        return Some((video + audio) * 1_000.0 * duration / 8.0);
    }

    let (width, height) = output_dimensions(config, metadata)?;
    let pixels = f64::from(width) * f64::from(height) / (1_920.0 * 1_080.0);
    let fps = output_fps(config, metadata).unwrap_or(30.0) / 30.0;
    let video_kbps = if is_gif_container(&config.container) {
        6_000.0 * pixels * fps * f64::from(config.gif_colors) / 256.0
    } else if config.video_codec == "prores" {
        147_000.0 * pixels * fps
    } else if quality_control(config)
        .is_some_and(|control| control.target == QualityTarget::Bitrate)
    {
        f64::from(bitrate_mbps(config)) * 1_000.0
    } else {
        let crf = if is_hardware_video_codec(&config.video_codec) {
            // Maps quality 1..=100 onto roughly the same CRF range the NVENC mapping uses.
            51.0 - f64::from(config.quality) / 2.0
        } else {
            f64::from(config.crf)
        };
        8_000.0 * pixels * fps * ((23.0 - crf) / 6.0).exp2() * codec_efficiency(&config.video_codec)
    };
    Some((video_kbps + audio) * 1_000.0 * duration / 8.0)
}

pub(super) fn format_size(bytes: f64) -> String {
    let megabytes = bytes / 1_000_000.0;
    if megabytes >= 1_000.0 {
        format!("{:.1} GB", megabytes / 1_000.0)
    } else if megabytes < 10.0 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{megabytes:.0} MB")
    }
}

/// Where an export started from the dialog stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ExportPhase {
    /// Nothing exporting: the dialog shows the settings.
    Idle,
    /// `progress` is the mean completed fraction across the exported files.
    Running {
        progress: f32,
    },
    Done {
        completed: usize,
        failed: usize,
    },
}

pub(super) fn export_phase(files: &[FileItem], task_ids: &[String]) -> ExportPhase {
    let tasks: Vec<_> = files
        .iter()
        .filter(|file| task_ids.contains(&file.id))
        .collect();
    let running = tasks.iter().any(|file| {
        matches!(
            file.status,
            FileStatus::Queued
                | FileStatus::Converting
                | FileStatus::Paused
                | FileStatus::Cancelling
        )
    });
    if running {
        let total: u32 = tasks
            .iter()
            .map(|file| match file.status {
                FileStatus::Completed | FileStatus::Error => 100,
                _ => u32::from(file.progress_percent),
            })
            .sum();
        let progress = u32_to_f32(total) / 100.0 / usize_to_f32(tasks.len().max(1));
        return ExportPhase::Running { progress };
    }
    let completed = tasks
        .iter()
        .filter(|file| file.status == FileStatus::Completed)
        .count();
    let failed = tasks
        .iter()
        .filter(|file| file.status == FileStatus::Error)
        .count();
    if completed + failed == 0 {
        ExportPhase::Idle
    } else {
        ExportPhase::Done { completed, failed }
    }
}

/// Seconds left at the average rate so far, once enough of the export has run to judge it.
pub(super) fn remaining_seconds(elapsed: f64, progress: f32) -> Option<f64> {
    let progress = f64::from(progress);
    if elapsed < 1.0 || !(0.02..1.0).contains(&progress) {
        return None;
    }
    Some(elapsed * (1.0 - progress) / progress)
}

/// "About 4 s left", or whole minutes from a minute up.
pub(super) fn format_remaining(seconds: f64) -> String {
    let seconds = seconds.ceil().max(1.0);
    if seconds < 60.0 {
        format!("About {seconds:.0} s left")
    } else {
        format!("About {:.0} min left", (seconds / 60.0).round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CropSettings, CutSegment};

    #[test]
    fn remaining_seconds_waits_for_enough_progress() {
        assert_eq!(remaining_seconds(0.5, 0.5), None);
        assert_eq!(remaining_seconds(10.0, 0.01), None);
        assert_eq!(remaining_seconds(10.0, 1.0), None);
        let left = remaining_seconds(3.0, 0.3).expect("30% after 3 s should estimate");
        assert!((left - 7.0).abs() < 1e-3);
    }

    #[test]
    fn format_remaining_uses_seconds_then_minutes() {
        assert_eq!(format_remaining(3.2), "About 4 s left");
        assert_eq!(format_remaining(0.1), "About 1 s left");
        assert_eq!(format_remaining(59.0), "About 59 s left");
        assert_eq!(format_remaining(150.0), "About 3 min left");
    }

    fn video_metadata(width: u32, height: u32, fps: f64) -> SourceMetadata {
        SourceMetadata {
            width: Some(width),
            height: Some(height),
            frame_rate: Some(fps),
            video_codec: Some("h264".to_string()),
            ..SourceMetadata::default()
        }
    }

    #[test]
    fn preset_resolutions_keep_aspect_with_even_width() {
        let metadata = video_metadata(1920, 1080, 30.0);
        let mut config = ConversionConfig::default();
        assert_eq!(
            output_dimensions(&config, Some(&metadata)),
            Some((1920, 1080))
        );
        config.resolution = "720p".to_string();
        assert_eq!(
            output_dimensions(&config, Some(&metadata)),
            Some((1280, 720))
        );
        config.resolution = "480p".to_string();
        assert_eq!(
            output_dimensions(&config, Some(&metadata)),
            Some((854, 480))
        );
    }

    #[test]
    fn rotation_and_crop_change_the_source_frame() {
        let metadata = video_metadata(1920, 1080, 30.0);
        let mut config = ConversionConfig {
            rotation: "90".to_string(),
            ..ConversionConfig::default()
        };
        assert_eq!(
            source_dimensions(&config, Some(&metadata)),
            Some((1080, 1920))
        );
        config.crop = Some(CropSettings {
            enabled: true,
            width: 640,
            height: 360,
            ..CropSettings::default()
        });
        assert_eq!(
            source_dimensions(&config, Some(&metadata)),
            Some((640, 360))
        );
    }

    #[test]
    fn custom_size_fills_a_missing_side_from_the_source_aspect() {
        let metadata = video_metadata(1920, 1080, 30.0);
        let config = ConversionConfig {
            resolution: "custom".to_string(),
            custom_width: Some("1280".to_string()),
            ..ConversionConfig::default()
        };
        assert_eq!(
            output_dimensions(&config, Some(&metadata)),
            Some((1280, 720))
        );
        assert_eq!(custom_dimensions_error(&config), None);
    }

    #[test]
    fn custom_size_rejects_odd_tiny_or_missing_values() {
        let mut config = ConversionConfig {
            resolution: "custom".to_string(),
            ..ConversionConfig::default()
        };
        assert!(custom_dimensions_error(&config).is_some());
        config.custom_width = Some("641".to_string());
        assert!(custom_dimensions_error(&config).is_some());
        config.custom_width = Some("8".to_string());
        assert!(custom_dimensions_error(&config).is_some());
        config.custom_width = Some("640".to_string());
        config.custom_height = Some("360".to_string());
        assert_eq!(custom_dimensions_error(&config), None);
    }

    #[test]
    fn scaled_even_rounds_to_even_values() {
        assert_eq!(scaled_even(480, 1080, 1920), 854);
        assert_eq!(scaled_even(1000, 1920, 1080), 562);
        assert_eq!(scaled_even(10, 0, 99), 99);
    }

    #[test]
    fn rates_format_without_trailing_zeros() {
        assert_eq!(format_rate(30.0), "30");
        assert_eq!(format_rate(29.97), "29.97");
        assert_eq!(format_rate(23.976_023), "23.976");
        assert_eq!(fps_option_label("original", Some(30.0)), "Source, 30 fps");
        assert_eq!(fps_option_label("original", None), "Source");
        assert_eq!(fps_option_label("24", None), "24 fps");
    }

    #[test]
    fn quality_control_follows_codec_and_mode() {
        let mut config = ConversionConfig {
            crf: 18,
            ..ConversionConfig::default()
        };
        let control = |config: &ConversionConfig| quality_control(config).expect("has quality");
        let crf = control(&config);
        assert_eq!(crf.target, QualityTarget::Crf);
        assert_eq!((crf.position, crf.max), (33, 51));
        assert_eq!(crf.value, "CRF 18");
        assert_eq!(crf.hint, Some(QUALITY_CLEAN));
        config.crf = 10;
        assert_eq!(control(&config).hint, Some(QUALITY_LARGE));
        config.crf = 30;
        assert_eq!(control(&config).hint, Some(QUALITY_SMALL));

        config.video_codec = "h264_nvenc".to_string();
        assert_eq!(control(&config).target, QualityTarget::Quality);

        config.video_bitrate_mode = "bitrate".to_string();
        config.video_bitrate = "7500".to_string();
        let bitrate = control(&config);
        assert_eq!(bitrate.target, QualityTarget::Bitrate);
        assert_eq!(bitrate.value, "8 Mbps");

        config.video_bitrate_mode = "crf".to_string();
        config.video_codec = "mpeg2video".to_string();
        let mpeg2 = control(&config);
        assert_eq!(mpeg2.target, QualityTarget::Bitrate);
        assert!(!mpeg2.mode_selectable);

        config.video_codec = "prores".to_string();
        assert_eq!(quality_control(&config), None);
    }

    #[test]
    fn advanced_summary_names_the_encoder_and_its_speed() {
        let mut config = ConversionConfig::default();
        assert_eq!(advanced_summary(&config), "H.264, medium");
        config.video_codec = "libsvtav1".to_string();
        config.preset = "slower".to_string();
        assert_eq!(advanced_summary(&config), "AV1, preset 4");
        config.video_codec = "prores".to_string();
        assert_eq!(advanced_summary(&config), "ProRes");
    }

    #[test]
    fn settings_that_only_add_size_get_a_note() {
        let metadata = video_metadata(1920, 1080, 30.0);
        let mut config = ConversionConfig::default();
        assert_eq!(settings_note(&config, Some(&metadata)), None);
        config.fps = "60".to_string();
        assert!(
            settings_note(&config, Some(&metadata)).is_some_and(|note| note.contains("30 fps"))
        );
        config.resolution = "custom".to_string();
        config.custom_width = Some("3840".to_string());
        config.custom_height = Some("2160".to_string());
        assert!(
            settings_note(&config, Some(&metadata))
                .is_some_and(|note| note.contains("1920 × 1080"))
        );
        assert_eq!(settings_note(&config, None), None);
    }

    #[test]
    fn sound_is_summed_up_with_its_codec_and_rate() {
        let config = ConversionConfig {
            audio_bitrate: "256".to_string(),
            audio_channels: "stereo".to_string(),
            ..ConversionConfig::default()
        };
        assert_eq!(sound_summary(&config, None), "AAC, 256 kbps");
        assert_eq!(
            audio_section_summary(&config, None),
            "Stereo, AAC, 256 kbps"
        );
        let silent = SourceMetadata {
            audio_tracks: Vec::new(),
            ..video_metadata(1920, 1080, 30.0)
        };
        assert_eq!(sound_summary(&config, Some(&silent)), "None");
        assert_eq!(audio_section_summary(&config, Some(&silent)), "No sound");
        let flac = ConversionConfig {
            container: "mkv".to_string(),
            audio_codec: "flac".to_string(),
            ..ConversionConfig::default()
        };
        assert_eq!(sound_summary(&flac, None), "FLAC, lossless");
    }

    #[test]
    fn the_bitrate_menu_holds_steady_and_variable_rates() {
        let mut config = ConversionConfig {
            audio_codec: "mp3".to_string(),
            audio_bitrate: "160".to_string(),
            ..ConversionConfig::default()
        };
        let current = |config: &ConversionConfig| {
            audio_rate_options(config)
                .into_iter()
                .filter(|(_, _, current)| *current)
                .map(|(rate, label, _)| (rate, label))
                .collect::<Vec<_>>()
        };
        // A rate from a preset or an older project stays selectable.
        assert_eq!(
            current(&config),
            [(AudioRate::Target("160".to_string()), "160 kbps".to_string())]
        );
        assert!(
            audio_rate_options(&config)
                .iter()
                .all(|(rate, _, _)| *rate != AudioRate::Target("384".to_string()))
        );

        config.audio_bitrate_mode = "vbr".to_string();
        config.audio_quality = "0".to_string();
        assert_eq!(
            current(&config),
            [(
                AudioRate::Variable(0),
                "Variable, about 245 kbps".to_string()
            )]
        );
        let options = audio_rate_options(&config);
        assert_eq!(
            options.last().map(|(rate, ..)| rate),
            Some(&AudioRate::Variable(0))
        );

        config.audio_codec = "aac".to_string();
        config.audio_bitrate_mode = "bitrate".to_string();
        assert!(
            audio_rate_options(&config)
                .iter()
                .all(|(rate, _, _)| matches!(rate, AudioRate::Target(_)))
        );
    }

    #[test]
    fn svt_av1_speed_presets_show_the_encoder_preset_number() {
        assert_eq!(
            native_speed_preset("libsvtav1", "slower").as_deref(),
            Some("preset 4")
        );
        assert_eq!(
            native_speed_preset("libsvtav1", "medium").as_deref(),
            Some("preset 8")
        );
        assert_eq!(native_speed_preset("libx264", "slower"), None);
        assert_eq!(native_speed_preset("hevc_nvenc", "slow"), None);
    }

    #[test]
    fn speed_presets_respect_the_encoder() {
        assert_eq!(speed_presets("libx264").len(), 9);
        assert_eq!(
            speed_presets("h264_nvenc")
                .into_iter()
                .map(|(preset, _)| preset)
                .collect::<Vec<_>>(),
            vec!["fast", "medium", "slow"]
        );
        assert!(speed_presets("h264_videotoolbox").is_empty());
        assert!(speed_presets("gif").is_empty());
    }

    #[test]
    fn switching_to_gif_shrinks_full_size_exports() {
        let mut config = ConversionConfig::default();
        assert!(apply_export_format(&mut config, "gif"));
        assert_eq!(config.container, "gif");
        assert_eq!(config.resolution, "480p");
        assert_eq!(config.fps, "15");

        assert!(apply_export_format(&mut config, "mp4"));
        assert_eq!(config.fps, "original");
        assert_eq!(config.resolution, "480p");
    }

    #[test]
    fn webm_then_mov_swaps_opus_for_a_mov_audio_codec() {
        let mut config = ConversionConfig::default();
        apply_export_format(&mut config, "webm");
        assert_eq!(config.audio_codec, "libopus");
        apply_export_format(&mut config, "mov");
        assert_eq!(config.audio_codec, "aac");
    }

    #[test]
    fn saved_mov_with_opus_is_repaired_before_export() {
        let mut config = ConversionConfig {
            container: "mov".to_string(),
            audio_codec: "libopus".to_string(),
            ..ConversionConfig::default()
        };
        assert!(crate::settings::normalize_output_config(&mut config, None));
        assert_eq!(config.audio_codec, "aac");
    }

    #[test]
    fn output_duration_subtracts_trim_and_cuts() {
        let config = ConversionConfig {
            start_time: Some("00:00:02".to_string()),
            end_time: Some("00:00:20".to_string()),
            cut_segments: vec![CutSegment {
                start_time: "00:00:05".to_string(),
                end_time: "00:00:08".to_string(),
            }],
            ..ConversionConfig::default()
        };
        assert!((output_duration_seconds(&config, 30.0) - 15.0).abs() < 1e-9);
        assert!((output_duration_seconds(&ConversionConfig::default(), 24.0) - 24.0).abs() < 1e-9);
    }

    #[test]
    fn size_estimate_scales_with_quality_and_resolution() {
        let metadata = video_metadata(1920, 1080, 30.0);
        let mut config = ConversionConfig::default();
        let base = estimate_size_bytes(&config, Some(&metadata), 10.0).expect("estimate");
        config.crf = 29;
        let smaller = estimate_size_bytes(&config, Some(&metadata), 10.0).expect("estimate");
        assert!(smaller < base);
        config.crf = 23;
        config.resolution = "720p".to_string();
        let lower = estimate_size_bytes(&config, Some(&metadata), 10.0).expect("estimate");
        assert!(lower < base);
        assert_eq!(estimate_size_bytes(&config, Some(&metadata), 0.0), None);
        assert_eq!(estimate_size_bytes(&config, None, 10.0), None);
    }

    #[test]
    fn sizes_format_by_magnitude() {
        assert_eq!(format_size(8_400_000.0), "8.4 MB");
        assert_eq!(format_size(54_000_000.0), "54 MB");
        assert_eq!(format_size(1_260_000_000.0), "1.3 GB");
    }

    fn file(id: &str, status: FileStatus, progress: u8) -> FileItem {
        FileItem {
            status,
            progress_percent: progress,
            ..FileItem::from_path(id, format!("/tmp/{id}.mp4"), 10)
        }
    }

    #[test]
    fn export_phase_tracks_the_started_tasks() {
        let ids = vec!["a".to_string(), "b".to_string()];
        assert_eq!(export_phase(&[], &[]), ExportPhase::Idle);

        let files = [
            file("a", FileStatus::Converting, 50),
            file("b", FileStatus::Completed, 100),
        ];
        let ExportPhase::Running { progress } = export_phase(&files, &ids) else {
            panic!("expected a running export");
        };
        assert!((progress - 0.75).abs() < 1e-6);

        let files = [
            file("a", FileStatus::Completed, 100),
            file("b", FileStatus::Error, 0),
        ];
        assert_eq!(
            export_phase(&files, &ids),
            ExportPhase::Done {
                completed: 1,
                failed: 1
            }
        );

        let files = [
            file("a", FileStatus::Idle, 0),
            file("b", FileStatus::Idle, 0),
        ];
        assert_eq!(export_phase(&files, &ids), ExportPhase::Idle);
    }

    #[test]
    fn audio_bitrate_is_checked_against_the_codec() {
        let mut config = ConversionConfig {
            audio_bitrate: "192".to_string(),
            ..ConversionConfig::default()
        };
        assert_eq!(audio_bitrate_error(&config), None);
        config.audio_bitrate = "16".to_string();
        assert_eq!(
            audio_bitrate_error(&config).as_deref(),
            Some("Choose a bitrate from 32 to 640 kbps")
        );
        config.audio_bitrate = String::new();
        assert!(audio_bitrate_error(&config).is_some());

        config.audio_codec = "libopus".to_string();
        config.audio_bitrate = "600".to_string();
        assert_eq!(
            audio_bitrate_error(&config).as_deref(),
            Some("Choose a bitrate from 32 to 512 kbps")
        );

        config.audio_codec = "mp2".to_string();
        config.audio_bitrate = "200".to_string();
        assert!(audio_bitrate_error(&config).is_some());
        config.audio_bitrate = "192".to_string();
        assert_eq!(audio_bitrate_error(&config), None);

        // Lossless and VBR audio have no bitrate to check.
        config.audio_codec = "alac".to_string();
        config.audio_bitrate = "0".to_string();
        assert_eq!(audio_bitrate_error(&config), None);
        config.audio_codec = "mp3".to_string();
        config.audio_bitrate_mode = "vbr".to_string();
        assert_eq!(audio_bitrate_error(&config), None);
    }
}
