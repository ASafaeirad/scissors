use std::fmt::Write as _;

use crate::{
    error::ConversionError,
    filters::{
        PREVIEW_OUTPUT_LABEL, VisualFilterBase, VisualFilterProfile, build_audio_filters,
        build_visual_filter_complex, has_overlay,
    },
    types::ConversionConfig,
};

const MIN_PREVIEW_DIMENSION: u32 = 16;
/// Slowest preview playback rate. `atempo` accepts no less in one stage.
pub const MIN_PREVIEW_PLAYBACK_RATE: f64 = 0.5;
/// Fastest preview playback rate.
pub const MAX_PREVIEW_PLAYBACK_RATE: f64 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFfmpegOptions {
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
    pub realtime: bool,
    /// Preview speed multiplier. Only realtime pacing follows it: frames keep
    /// source timestamps and the caller presents them faster.
    pub playback_rate: f64,
    pub precise_seek: bool,
    pub source_is_image: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewAudioFfmpegOptions {
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    pub sample_rate: u32,
    pub channels: u16,
    pub realtime: bool,
    /// Preview speed multiplier. The PCM output is time-stretched to it
    /// without changing pitch, so the output runs on the wall clock.
    pub playback_rate: f64,
    pub precise_seek: bool,
    pub selected_track: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFfmpegPlan {
    pub args: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frame_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewAudioFfmpegPlan {
    pub args: Vec<String>,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PreviewGeometry {
    preview_width: u32,
    preview_height: u32,
}

/// Builds an `FFmpeg` command plan that streams low-resolution BGRA preview
/// frames to stdout.
///
/// # Errors
///
/// Returns an error when the requested preview bounds, FPS, seek position, or
/// frame byte size are invalid.
pub fn build_ffmpeg_preview_args(
    input: &str,
    config: &ConversionConfig,
    options: &PreviewFfmpegOptions,
) -> Result<PreviewFfmpegPlan, ConversionError> {
    validate_preview_options(input, options)?;
    if !config.timeline_sources.is_empty() {
        return build_project_preview(config, options);
    }

    let fps = effective_preview_fps(config, options.fps);
    let geometry = preview_geometry(config, options)?;
    let frame_bytes = frame_bytes(geometry.preview_width, geometry.preview_height)?;
    let base = if options.source_is_image {
        VisualFilterBase::Image
    } else {
        VisualFilterBase::Video
    };
    let graph = build_visual_filter_complex(
        config,
        VisualFilterProfile::PreviewLowRes {
            base,
            width: geometry.preview_width,
            height: geometry.preview_height,
            fps,
        },
    );

    let mut args = vec![
        "-hide_banner".to_string(),
        "-nostdin".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
    ];

    if options.start_seconds > 0.0 {
        args.push("-ss".to_string());
        args.push(format_seconds(options.start_seconds));
        if !options.precise_seek {
            args.push("-noaccurate_seek".to_string());
        }
    }
    if options.realtime {
        args.push("-readrate".to_string());
        args.push(format_rate(options.playback_rate));
    }
    args.push("-i".to_string());
    args.push(input.to_string());

    if has_overlay(config)
        && let Some(overlay) = &config.overlay
    {
        args.push("-i".to_string());
        args.push(overlay.path.clone());
    }

    if let Some(duration) = preview_duration(options) {
        args.push("-t".to_string());
        args.push(format_seconds(duration));
    }

    args.extend([
        "-filter_complex".to_string(),
        graph,
        "-map".to_string(),
        format!("[{PREVIEW_OUTPUT_LABEL}]"),
        "-an".to_string(),
        "-sn".to_string(),
        "-dn".to_string(),
        "-pix_fmt".to_string(),
        "bgra".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "pipe:1".to_string(),
    ]);

    Ok(PreviewFfmpegPlan {
        args,
        width: geometry.preview_width,
        height: geometry.preview_height,
        fps,
        frame_bytes,
    })
}

/// Builds an `FFmpeg` command plan that streams decoded preview audio as PCM
/// samples to stdout.
///
/// # Errors
///
/// Returns an error when the requested sample format, seek position, or input
/// path is invalid.
pub fn build_ffmpeg_preview_audio_args(
    input: &str,
    config: &ConversionConfig,
    options: &PreviewAudioFfmpegOptions,
) -> Result<PreviewAudioFfmpegPlan, ConversionError> {
    validate_preview_audio_options(input, options)?;
    if !config.timeline_sources.is_empty() {
        return Ok(build_project_audio_preview(config, options));
    }

    let mut args = vec![
        "-hide_banner".to_string(),
        "-nostdin".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
    ];

    if options.start_seconds > 0.0 {
        args.push("-ss".to_string());
        args.push(format_seconds(options.start_seconds));
        if !options.precise_seek {
            args.push("-noaccurate_seek".to_string());
        }
    }
    if options.realtime && !crate::audio_timeline::has_external_audio(config) {
        args.push("-readrate".to_string());
        args.push(format_rate(options.playback_rate));
    }
    args.push("-i".to_string());
    args.push(input.to_string());

    if crate::audio_timeline::has_external_audio(config) {
        crate::audio_timeline::add_inputs(&mut args, config);
    }
    let tempo = crate::project_timeline::speed_audio_filters(options.playback_rate);
    if let Some(duration) = audio_preview_duration(options) {
        // `-t` limits the output, which `atempo` has already shortened.
        args.push("-t".to_string());
        args.push(format_seconds(duration / options.playback_rate));
    }

    if crate::audio_timeline::has_external_audio(config) {
        let duration = audio_preview_duration(options).unwrap_or(3600.0);
        let tracks: Vec<u32> = config
            .selected_audio_tracks
            .iter()
            .copied()
            .filter(|track| *track == options.selected_track)
            .collect();
        let mut graph =
            crate::audio_timeline::mix_graph(config, 1, &tracks, options.start_seconds, duration);
        let mut output_filters = tempo.clone();
        if options.realtime {
            // Pace the mixed output, including generated silence before delayed clips.
            output_filters.push("arealtime".to_string());
        }
        if !output_filters.is_empty() {
            graph = graph.replace(
                "[scissors_audio_out]",
                &format!(",{}[scissors_audio_out]", output_filters.join(",")),
            );
        }
        crate::audio_timeline::add_graph(&mut args, graph);
    }
    args.push("-vn".to_string());
    args.push("-sn".to_string());
    args.push("-dn".to_string());
    if !crate::audio_timeline::has_external_audio(config) {
        args.push("-map".to_string());
        args.push(format!("0:{}", options.selected_track));
    }

    let mut audio_filters = build_audio_filters(config);
    audio_filters.extend(tempo);
    if !crate::audio_timeline::has_external_audio(config) && !audio_filters.is_empty() {
        args.push("-af".to_string());
        args.push(audio_filters.join(","));
    }

    args.extend([
        "-ac".to_string(),
        options.channels.to_string(),
        "-ar".to_string(),
        options.sample_rate.to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "pipe:1".to_string(),
    ]);

    Ok(PreviewAudioFfmpegPlan {
        args,
        sample_rate: options.sample_rate,
        channels: options.channels,
    })
}

fn validate_preview_options(
    input: &str,
    options: &PreviewFfmpegOptions,
) -> Result<(), ConversionError> {
    if input.trim().is_empty() {
        return Err(ConversionError::InvalidInput(
            "Preview input path cannot be empty".to_string(),
        ));
    }
    if !options.start_seconds.is_finite() || options.start_seconds < 0.0 {
        return Err(ConversionError::InvalidInput(
            "Preview start position must be a positive finite number".to_string(),
        ));
    }
    if let Some(end_seconds) = options.end_seconds
        && (!end_seconds.is_finite() || end_seconds <= options.start_seconds)
    {
        return Err(ConversionError::InvalidInput(
            "Preview end position must be greater than start position".to_string(),
        ));
    }
    if options.max_width == 0 || options.max_height == 0 {
        return Err(ConversionError::InvalidInput(
            "Preview maximum dimensions must be non-zero".to_string(),
        ));
    }
    if options.fps == 0 {
        return Err(ConversionError::InvalidInput(
            "Preview FPS must be non-zero".to_string(),
        ));
    }
    validate_playback_rate(options.playback_rate)
}

fn preview_duration(options: &PreviewFfmpegOptions) -> Option<f64> {
    options
        .end_seconds
        .map(|end_seconds| end_seconds - options.start_seconds)
        .filter(|duration| duration.is_finite() && *duration > 0.0)
}

fn validate_preview_audio_options(
    input: &str,
    options: &PreviewAudioFfmpegOptions,
) -> Result<(), ConversionError> {
    if input.trim().is_empty() {
        return Err(ConversionError::InvalidInput(
            "Preview input path cannot be empty".to_string(),
        ));
    }
    if !options.start_seconds.is_finite() || options.start_seconds < 0.0 {
        return Err(ConversionError::InvalidInput(
            "Preview start position must be a positive finite number".to_string(),
        ));
    }
    if let Some(end_seconds) = options.end_seconds
        && (!end_seconds.is_finite() || end_seconds <= options.start_seconds)
    {
        return Err(ConversionError::InvalidInput(
            "Preview end position must be greater than start position".to_string(),
        ));
    }
    if options.sample_rate == 0 {
        return Err(ConversionError::InvalidInput(
            "Preview audio sample rate must be non-zero".to_string(),
        ));
    }
    if options.channels == 0 {
        return Err(ConversionError::InvalidInput(
            "Preview audio channel count must be non-zero".to_string(),
        ));
    }
    validate_playback_rate(options.playback_rate)
}

fn validate_playback_rate(rate: f64) -> Result<(), ConversionError> {
    if (MIN_PREVIEW_PLAYBACK_RATE..=MAX_PREVIEW_PLAYBACK_RATE).contains(&rate) {
        return Ok(());
    }
    Err(ConversionError::InvalidInput(format!(
        "Preview playback rate must be between {MIN_PREVIEW_PLAYBACK_RATE} and {MAX_PREVIEW_PLAYBACK_RATE}"
    )))
}

fn audio_preview_duration(options: &PreviewAudioFfmpegOptions) -> Option<f64> {
    options
        .end_seconds
        .map(|end_seconds| end_seconds - options.start_seconds)
        .filter(|duration| duration.is_finite() && *duration > 0.0)
}

fn effective_preview_fps(config: &ConversionConfig, preview_fps: u32) -> u32 {
    config
        .fps
        .parse::<u32>()
        .ok()
        .filter(|fps| *fps > 0)
        .map_or(preview_fps, |export_fps| export_fps.min(preview_fps).max(1))
}

fn preview_geometry(
    config: &ConversionConfig,
    options: &PreviewFfmpegOptions,
) -> Result<PreviewGeometry, ConversionError> {
    let mut export = export_dimensions(config, options)?;
    if !options.source_is_image {
        export.width = ceil_even_dimension(export.width);
        export.height = ceil_even_dimension(export.height);
    }

    let preview = fit_dimensions(
        export.width,
        export.height,
        options.max_width,
        options.max_height,
    );

    Ok(PreviewGeometry {
        preview_width: preview.width,
        preview_height: preview.height,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dimensions {
    width: u32,
    height: u32,
}

fn export_dimensions(
    config: &ConversionConfig,
    options: &PreviewFfmpegOptions,
) -> Result<Dimensions, ConversionError> {
    let (source_width, source_height) = match (options.source_width, options.source_height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => (width, height),
        (Some(_), Some(_)) => {
            return Err(ConversionError::InvalidInput(
                "Preview source dimensions must be non-zero".to_string(),
            ));
        }
        _ => source_dimensions_from_custom_resolution(config).ok_or_else(|| {
            ConversionError::InvalidInput(
                "Preview source dimensions are required for dynamic output geometry".to_string(),
            )
        })?,
    };

    let mut dimensions = Dimensions {
        width: source_width,
        height: source_height,
    };

    if matches!(config.rotation.as_str(), "90" | "270") {
        dimensions = Dimensions {
            width: dimensions.height,
            height: dimensions.width,
        };
    }

    if let Some(crop) = &config.crop
        && crop.enabled
    {
        dimensions = Dimensions {
            width: rounded_dimension(crop.width, 1.0),
            height: rounded_dimension(crop.height, 1.0),
        };
    }

    Ok(apply_resolution_dimensions(config, dimensions))
}

fn source_dimensions_from_custom_resolution(config: &ConversionConfig) -> Option<(u32, u32)> {
    if config.resolution != "custom" {
        return None;
    }
    let width = parse_dimension(config.custom_width.as_deref())?;
    let height = parse_dimension(config.custom_height.as_deref())?;
    Some((width, height))
}

fn apply_resolution_dimensions(config: &ConversionConfig, dimensions: Dimensions) -> Dimensions {
    if config.resolution == "original" {
        return dimensions;
    }

    if config.resolution == "custom" {
        let width = parse_dimension(config.custom_width.as_deref());
        let height = parse_dimension(config.custom_height.as_deref());
        return match (width, height) {
            (Some(width), Some(height)) => Dimensions { width, height },
            (Some(width), None) => Dimensions {
                width,
                height: scaled_dimension(dimensions.height, width, dimensions.width, false),
            },
            (None, Some(height)) => Dimensions {
                width: scaled_dimension(dimensions.width, height, dimensions.height, true),
                height,
            },
            (None, None) => dimensions,
        };
    }

    let Some(target_height) = (match config.resolution.as_str() {
        "1080p" => Some(1080),
        "720p" => Some(720),
        "480p" => Some(480),
        _ => None,
    }) else {
        return dimensions;
    };

    Dimensions {
        width: scaled_dimension(dimensions.width, target_height, dimensions.height, true),
        height: target_height,
    }
}

fn fit_dimensions(
    source_width: u32,
    source_height: u32,
    max_width: u32,
    max_height: u32,
) -> Dimensions {
    let width_scale = f64::from(max_width) / f64::from(source_width);
    let height_scale = f64::from(max_height) / f64::from(source_height);
    let scale = width_scale.min(height_scale).min(1.0);

    Dimensions {
        width: floor_even_dimension(round_to_u32(f64::from(source_width) * scale)),
        height: floor_even_dimension(round_to_u32(f64::from(source_height) * scale)),
    }
}

fn scaled_dimension(
    source_dimension: u32,
    target_dimension: u32,
    source_reference: u32,
    even: bool,
) -> u32 {
    let raw =
        f64::from(source_dimension) * f64::from(target_dimension) / f64::from(source_reference);
    let rounded = round_to_u32(raw);
    if even {
        floor_even_dimension(rounded)
    } else {
        rounded.max(1)
    }
}

fn parse_dimension(value: Option<&str>) -> Option<u32> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "-1")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0)
}

fn rounded_dimension(value: f64, min_value: f64) -> u32 {
    let rounded = value.max(min_value).round();
    round_to_u32(rounded)
}

fn round_to_u32(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 1;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "preview dimensions are finite and clamped into u32 range"
    )]
    let converted = value.round().min(f64::from(u32::MAX)) as u32;
    converted.max(1)
}

fn ceil_even_dimension(value: u32) -> u32 {
    value.max(2).next_multiple_of(2)
}

fn floor_even_dimension(value: u32) -> u32 {
    let value = value.max(MIN_PREVIEW_DIMENSION);
    if value.is_multiple_of(2) {
        value
    } else {
        value - 1
    }
}

fn frame_bytes(width: u32, height: u32) -> Result<usize, ConversionError> {
    let pixels = width.checked_mul(height).ok_or_else(|| {
        ConversionError::InvalidInput("Preview frame dimensions are too large".to_string())
    })?;
    let bytes = pixels.checked_mul(4).ok_or_else(|| {
        ConversionError::InvalidInput("Preview frame byte size is too large".to_string())
    })?;
    usize::try_from(bytes).map_err(|_| {
        ConversionError::InvalidInput("Preview frame byte size is too large".to_string())
    })
}

fn format_seconds(seconds: f64) -> String {
    format!("{seconds:.3}")
}

fn format_rate(rate: f64) -> String {
    format!("{rate}")
}

/// Runs the graph's `label` output through `filters` and returns the new label.
fn extend_graph_output(args: &mut [String], label: &str, filters: &[String]) -> String {
    if filters.is_empty() {
        return label.to_string();
    }
    let output = format!("{label}_rate");
    if let Some(graph) = args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .and_then(|index| args.get_mut(index + 1))
    {
        let _ = write!(graph, ";[{label}]{}[{output}]", filters.join(","));
    }
    output
}

fn build_project_preview(
    config: &ConversionConfig,
    options: &PreviewFfmpegOptions,
) -> Result<PreviewFfmpegPlan, ConversionError> {
    let width = options.max_width.max(16) / 2 * 2;
    let height = options.max_height.max(16) / 2 * 2;
    let fps = options.fps;
    let end = options
        .end_seconds
        .unwrap_or_else(|| crate::project_timeline::duration_seconds(&config.timeline_sources));
    // Frames keep project timestamps, so faster playback only paces faster.
    let retimed_pacing = if options.realtime && (options.playback_rate - 1.0).abs() > f64::EPSILON {
        vec![format!(
            "realtime=speed={}",
            format_rate(options.playback_rate)
        )]
    } else {
        Vec::new()
    };
    let mut args = vec![
        "-hide_banner".to_string(),
        "-nostdin".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
        "-filter_complex_threads".to_string(),
        "1".to_string(),
    ];
    // Each clip gets its own decoder. A full thread pool per input increases
    // frame buffering, memory use and startup time for densely cut previews.
    crate::project_timeline::add_graph_with_decoder_threads(
        &mut args,
        &config.timeline_sources,
        &crate::project_timeline::RenderWindow {
            width,
            height,
            fps,
            start: options.start_seconds,
            end,
            video: true,
            audio: false,
            realtime: options.realtime && retimed_pacing.is_empty(),
        },
        Some(2),
    );
    let output = extend_graph_output(&mut args, "project_video_out", &retimed_pacing);
    args.extend([
        "-map".to_string(),
        format!("[{output}]"),
        "-an".to_string(),
        "-sn".to_string(),
        "-pix_fmt".to_string(),
        "bgra".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "pipe:1".to_string(),
    ]);
    Ok(PreviewFfmpegPlan {
        args,
        width,
        height,
        fps,
        frame_bytes: frame_bytes(width, height)?,
    })
}

fn build_project_audio_preview(
    config: &ConversionConfig,
    options: &PreviewAudioFfmpegOptions,
) -> PreviewAudioFfmpegPlan {
    let end = options
        .end_seconds
        .unwrap_or_else(|| crate::project_timeline::duration_seconds(&config.timeline_sources));
    let tempo = crate::project_timeline::speed_audio_filters(options.playback_rate);
    let mut args = vec![
        "-hide_banner".to_string(),
        "-nostdin".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
        "-filter_complex_threads".to_string(),
        "1".to_string(),
    ];
    crate::project_timeline::add_graph(
        &mut args,
        &config.timeline_sources,
        &crate::project_timeline::RenderWindow {
            width: 16,
            height: 16,
            fps: 30,
            start: options.start_seconds,
            end,
            video: false,
            audio: true,
            realtime: options.realtime && tempo.is_empty(),
        },
    );
    let mut output_filters = tempo.clone();
    if options.realtime && !tempo.is_empty() {
        // Pace after the stretch so the output runs on the wall clock.
        output_filters.push("arealtime".to_string());
    }
    let output = extend_graph_output(&mut args, "project_audio_out", &output_filters);
    args.extend([
        "-map".to_string(),
        format!("[{output}]"),
        "-vn".to_string(),
        "-sn".to_string(),
        "-ac".to_string(),
        options.channels.to_string(),
        "-ar".to_string(),
        options.sample_rate.to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "pipe:1".to_string(),
    ]);
    PreviewAudioFfmpegPlan {
        args,
        sample_rate: options.sample_rate,
        channels: options.channels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CropConfig, MetadataConfig, OverlayConfig};

    fn default_config() -> ConversionConfig {
        ConversionConfig {
            processing_mode: "reencode".to_string(),
            container: "mp4".to_string(),
            video_codec: "libx264".to_string(),
            video_bitrate_mode: "crf".to_string(),
            video_bitrate: "5000".to_string(),
            audio_codec: "aac".to_string(),
            audio_bitrate: "192".to_string(),
            audio_bitrate_mode: "bitrate".to_string(),
            audio_quality: "4".to_string(),
            audio_channels: "original".to_string(),
            audio_volume: 100.0,
            audio_normalize: false,
            video_filters: crate::types::VideoFiltersConfig::default(),
            audio_filters: crate::types::AudioFiltersConfig::default(),
            external_audio_tracks: vec![],
            timeline_sources: Vec::new(),
            selected_audio_tracks: vec![],
            resolution: "original".to_string(),
            custom_width: None,
            custom_height: None,
            scaling_algorithm: "lanczos".to_string(),
            fps: "original".to_string(),
            crf: 23,
            quality: 50,
            preset: "medium".to_string(),
            start_time: None,
            end_time: None,
            cut_segments: Vec::new(),
            metadata: MetadataConfig::default(),
            rotation: "0".to_string(),
            flip_horizontal: false,
            flip_vertical: false,
            crop: None,
            overlay: None,
            nvenc_spatial_aq: false,
            nvenc_temporal_aq: false,
            videotoolbox_allow_sw: false,
            hw_decode: false,
            pixel_format: "auto".to_string(),
            image_jpeg_quality: 85,
            image_jpeg_huffman: "optimal".to_string(),
            image_webp_lossless: false,
            image_webp_quality: 75,
            image_webp_compression: 4,
            image_webp_preset: "default".to_string(),
            image_png_compression: 9,
            image_png_prediction: "paeth".to_string(),
            image_tiff_compression: "packbits".to_string(),
            gif_colors: 256,
            gif_dither: "sierra2_4a".to_string(),
            gif_loop: 0,
        }
    }

    fn default_options() -> PreviewFfmpegOptions {
        PreviewFfmpegOptions {
            start_seconds: 12.345,
            end_seconds: Some(15.0),
            source_width: Some(1920),
            source_height: Some(1080),
            max_width: 1280,
            max_height: 720,
            fps: 30,
            realtime: true,
            playback_rate: 1.0,
            precise_seek: true,
            source_is_image: false,
        }
    }

    fn default_audio_options() -> PreviewAudioFfmpegOptions {
        PreviewAudioFfmpegOptions {
            start_seconds: 1.0,
            end_seconds: Some(3.5),
            sample_rate: 48_000,
            channels: 2,
            realtime: true,
            playback_rate: 1.0,
            precise_seek: true,
            selected_track: 0,
        }
    }

    #[test]
    fn build_ffmpeg_preview_args_streams_raw_bgra_to_stdout() {
        let plan = build_ffmpeg_preview_args("input.mp4", &default_config(), &default_options())
            .expect("preview args");

        assert!(plan.args.windows(2).any(|args| args == ["-f", "rawvideo"]));
        assert_eq!(plan.args.last(), Some(&"pipe:1".to_string()));
    }

    #[test]
    fn build_ffmpeg_preview_args_uses_bgra_filter_and_frame_size() {
        let plan = build_ffmpeg_preview_args("input.mp4", &default_config(), &default_options())
            .expect("preview args");

        assert!(plan.args.iter().any(|arg| arg.contains("format=bgra")));
        assert_eq!(plan.frame_bytes, 1280 * 720 * 4);
    }

    #[test]
    fn build_ffmpeg_preview_args_maps_overlay_to_preview_label() {
        let mut config = default_config();
        config.overlay = Some(OverlayConfig {
            enabled: true,
            path: "/tmp/logo.png".to_string(),
            x: 0.5,
            y: 0.5,
            width: 0.2,
            opacity: 0.75,
            anchor: "custom".to_string(),
        });

        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert!(
            plan.args
                .iter()
                .any(|arg| arg.contains("[preview_export]fps=30,scale=1280:720"))
        );
    }

    #[test]
    fn build_ffmpeg_preview_args_omits_encoder_only_args() {
        let plan = build_ffmpeg_preview_args("input.mp4", &default_config(), &default_options())
            .expect("preview args");

        assert!(
            !plan
                .args
                .iter()
                .any(|arg| matches!(arg.as_str(), "-c:v" | "-crf" | "-preset" | "-y"))
        );
    }

    #[test]
    fn build_ffmpeg_preview_args_scales_portrait_export_without_outer_canvas() {
        let mut config = default_config();
        config.resolution = "custom".to_string();
        config.custom_width = Some("1080".to_string());
        config.custom_height = Some("1920".to_string());
        config.crop = Some(CropConfig {
            enabled: true,
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 600.0,
            source_width: None,
            source_height: None,
            aspect_ratio: None,
        });

        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert_eq!(plan.width, 404);
        assert_eq!(plan.height, 720);
        assert!(plan.args.iter().any(|arg| {
            arg.contains("crop=300:600:10:20,scale=1080:1920:force_original_aspect_ratio=decrease")
                && arg.contains("scale=404:720")
                && !arg.contains("pad=404:720")
        }));
    }

    #[test]
    fn build_ffmpeg_preview_args_swaps_preview_dimensions_after_side_rotation() {
        let mut config = default_config();
        config.rotation = "90".to_string();

        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert_eq!(plan.width, 404);
        assert_eq!(plan.height, 720);
        assert_eq!(plan.frame_bytes, 404 * 720 * 4);
    }

    #[test]
    fn build_ffmpeg_preview_args_preserves_display_oriented_portrait_dimensions() {
        let mut options = default_options();
        options.source_width = Some(2160);
        options.source_height = Some(3840);

        let plan = build_ffmpeg_preview_args("iphone.mov", &default_config(), &options)
            .expect("display-oriented preview args");

        assert_eq!(
            (plan.width, plan.height, plan.frame_bytes),
            (404, 720, 404 * 720 * 4)
        );
    }

    #[test]
    fn build_ffmpeg_preview_args_uses_cropped_aspect_for_preview_dimensions() {
        let mut config = default_config();
        config.crop = Some(CropConfig {
            enabled: true,
            x: 420.0,
            y: 0.0,
            width: 1080.0,
            height: 1080.0,
            source_width: None,
            source_height: None,
            aspect_ratio: Some("1:1".to_string()),
        });

        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert_eq!(plan.width, 720);
        assert_eq!(plan.height, 720);
    }

    #[test]
    fn build_ffmpeg_preview_audio_args_streams_selected_track_as_pcm() {
        let mut options = default_audio_options();
        options.selected_track = 2;
        let mut config = default_config();
        config.audio_volume = 50.0;

        let plan = build_ffmpeg_preview_audio_args("input.mp4", &config, &options)
            .expect("audio preview args");

        assert!(plan.args.windows(2).any(|args| args == ["-map", "0:2"]));
        assert!(plan.args.windows(2).any(|args| args == ["-f", "f32le"]));
        assert!(plan.args.windows(2).any(|args| args == ["-t", "2.500"]));
        assert!(
            plan.args
                .windows(2)
                .any(|args| args == ["-af", "volume=0.500"])
        );
        assert_eq!(plan.args.last(), Some(&"pipe:1".to_string()));
    }

    #[test]
    fn effective_preview_fps_caps_to_export_fps_when_lower() {
        let mut config = default_config();
        config.fps = "15".to_string();

        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert_eq!(plan.fps, 15);
    }

    fn project_config() -> ConversionConfig {
        let mut config = default_config();
        config.selected_audio_tracks = vec![1];
        config.timeline_sources = vec![crate::types::TimelineSource {
            path: "/media/clip.mp4".to_string(),
            kind: "video".to_string(),
            offset_millis: 0,
            duration_millis: 10_000,
            muted: false,
            speed: 1.0,
            fade_in_millis: 0,
            fade_out_millis: 0,
            hidden: false,
            config: Box::new(config.clone()),
        }];
        config
    }

    fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|index| args.get(index + 1))
            .map(String::as_str)
    }

    #[test]
    fn preview_playback_rate_paces_video_reads_without_retiming_frames() {
        let options = PreviewFfmpegOptions {
            playback_rate: 1.5,
            ..default_options()
        };
        let plan =
            build_ffmpeg_preview_args("input.mp4", &default_config(), &options).expect("args");

        assert_eq!(arg_after(&plan.args, "-readrate"), Some("1.5"));
        assert_eq!(arg_after(&plan.args, "-t"), Some("2.655"));
        assert!(!plan.args.iter().any(|arg| arg.contains("setpts=PTS/")));
    }

    #[test]
    fn preview_playback_rate_stretches_audio_and_shortens_its_output() {
        let options = PreviewAudioFfmpegOptions {
            playback_rate: 2.0,
            ..default_audio_options()
        };
        let plan = build_ffmpeg_preview_audio_args("input.mp4", &default_config(), &options)
            .expect("args");

        assert_eq!(arg_after(&plan.args, "-readrate"), Some("2"));
        assert_eq!(arg_after(&plan.args, "-af"), Some("atempo=2.000000"));
        // 2.5 source seconds play in 1.25 output seconds.
        assert_eq!(arg_after(&plan.args, "-t"), Some("1.250"));
    }

    #[test]
    fn normal_playback_rate_adds_no_tempo_filter() {
        let plan = build_ffmpeg_preview_audio_args(
            "input.mp4",
            &default_config(),
            &default_audio_options(),
        )
        .expect("args");

        assert_eq!(arg_after(&plan.args, "-readrate"), Some("1"));
        assert!(!plan.args.iter().any(|arg| arg.contains("atempo")));
    }

    #[test]
    fn project_audio_preview_stretches_before_realtime_pacing() {
        let options = PreviewAudioFfmpegOptions {
            playback_rate: 1.5,
            ..default_audio_options()
        };
        let plan = build_ffmpeg_preview_audio_args("input.mp4", &project_config(), &options)
            .expect("args");
        let graph = arg_after(&plan.args, "-filter_complex").expect("graph");

        assert!(
            graph
                .ends_with(";[project_audio_out]atempo=1.500000,arealtime[project_audio_out_rate]")
        );
        assert!(!graph.contains(",arealtime[project_audio_out]"));
        assert_eq!(
            arg_after(&plan.args, "-map"),
            Some("[project_audio_out_rate]")
        );
    }

    #[test]
    fn project_video_preview_limits_decoder_threads_per_input() {
        let options = PreviewFfmpegOptions {
            start_seconds: 0.0,
            ..default_options()
        };
        let mut config = project_config();
        config
            .timeline_sources
            .push(config.timeline_sources[0].clone());
        let plan = build_ffmpeg_preview_args("input.mp4", &config, &options).expect("args");
        assert_eq!(
            plan.args
                .windows(3)
                .filter(|args| *args == ["-threads", "2", "-i"])
                .count(),
            2
        );
    }

    #[test]
    fn project_video_preview_paces_at_playback_rate() {
        let options = PreviewFfmpegOptions {
            playback_rate: 2.0,
            ..default_options()
        };
        let plan =
            build_ffmpeg_preview_args("input.mp4", &project_config(), &options).expect("args");
        let graph = arg_after(&plan.args, "-filter_complex").expect("graph");

        assert!(graph.ends_with(";[project_video_out]realtime=speed=2[project_video_out_rate]"));
        assert_eq!(
            arg_after(&plan.args, "-map"),
            Some("[project_video_out_rate]")
        );
    }

    #[test]
    fn preview_playback_rate_outside_supported_range_is_rejected() {
        for playback_rate in [0.25, 8.0, f64::NAN] {
            let options = PreviewAudioFfmpegOptions {
                playback_rate,
                ..default_audio_options()
            };
            assert!(
                build_ffmpeg_preview_audio_args("input.mp4", &default_config(), &options).is_err()
            );
            let options = PreviewFfmpegOptions {
                playback_rate,
                ..default_options()
            };
            assert!(build_ffmpeg_preview_args("input.mp4", &default_config(), &options).is_err());
        }
    }

    #[test]
    fn build_ffmpeg_preview_args_keeps_video_base_for_gif_output() {
        let mut config = default_config();
        config.container = "gif".to_string();
        let plan = build_ffmpeg_preview_args("input.mp4", &config, &default_options())
            .expect("preview args");

        assert!(plan.args.iter().any(|arg| arg.contains("ceil(iw/2)*2")));
    }
}
