//! How times and media names read across the editor.
use crate::numeric::{f64_to_u64, rounded_f64_to_u64};

/// Used for timecodes until a video with a known frame rate is on the timeline.
pub(super) const DEFAULT_FRAME_RATE: f64 = 30.0;

/// `MM:SS:FF`, with hours in front once they are needed.
pub(super) fn format_timecode(seconds: f64, frame_rate: f64) -> String {
    let frame_rate = if frame_rate.is_finite() && frame_rate >= 1.0 {
        frame_rate
    } else {
        DEFAULT_FRAME_RATE
    };
    let seconds = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let mut whole = f64_to_u64(seconds.floor());
    // A frame's own start time can sit a rounding error below its boundary.
    let mut frame = f64_to_u64(seconds.fract().mul_add(frame_rate, 1e-3).floor());
    if frame >= f64_to_u64(frame_rate.ceil()) {
        whole += 1;
        frame = 0;
    }
    let (minutes, rest) = (whole / 60 % 60, whole % 60);
    match whole / 3600 {
        0 => format!("{minutes:02}:{rest:02}:{frame:02}"),
        hours => format!("{hours}:{minutes:02}:{rest:02}:{frame:02}"),
    }
}

/// `0:24` or `1:02:03`, for lengths and ruler marks.
pub(super) fn format_clock(seconds: f64) -> String {
    let whole = rounded_f64_to_u64(seconds.max(0.0));
    let (minutes, rest) = (whole / 60 % 60, whole % 60);
    match whole / 3600 {
        0 => format!("{minutes}:{rest:02}"),
        hours => format!("{hours}:{minutes:02}:{rest:02}"),
    }
}

/// `14.0 s`, for the length of one clip.
pub(super) fn format_length(seconds: f64) -> String {
    format!("{:.1} s", seconds.max(0.0))
}

/// A media name without its extension, which the interface shows separately or not at all.
pub(super) fn display_name(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && extension.len() <= 5
                && extension.chars().all(|c| c.is_ascii_alphanumeric())
                && extension.chars().any(|c| c.is_ascii_alphabetic()) =>
        {
            stem
        }
        _ => name,
    }
}

/// How a codec `FFmpeg` reports is written: `h264` as `H.264`.
pub(super) fn codec_name(codec: &str) -> String {
    let codec = codec.trim();
    match codec.to_ascii_lowercase().as_str() {
        "h264" => "H.264".to_string(),
        "hevc" | "h265" => "H.265".to_string(),
        "prores" => "ProRes".to_string(),
        "opus" => "Opus".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "theora" => "Theora".to_string(),
        "mpeg2video" => "MPEG-2".to_string(),
        "mpeg4" => "MPEG-4".to_string(),
        "mjpeg" => "Motion JPEG".to_string(),
        "webp" => "WebP".to_string(),
        name if name.starts_with("pcm_") => "PCM".to_string(),
        name => name.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_count_frames_and_add_hours_only_when_needed() {
        assert_eq!(format_timecode(27.875, 24.0), "00:27:21");
        assert_eq!(format_timecode(60.0, 24.0), "01:00:00");
        assert_eq!(format_timecode(3_661.5, 30.0), "1:01:01:15");
        // Frame starts survive the round trip through seconds.
        for frame in 0..30_u32 {
            let seconds = 5.0 + f64::from(frame) / 29.97;
            assert_eq!(format_timecode(seconds, 29.97), format!("00:05:{frame:02}"));
        }
        assert_eq!(format_timecode(f64::NAN, 0.0), "00:00:00");
    }

    #[test]
    fn codecs_read_as_people_write_them() {
        assert_eq!(codec_name("h264"), "H.264");
        assert_eq!(codec_name("pcm_s16le"), "PCM");
        assert_eq!(codec_name(" aac "), "AAC");
    }

    #[test]
    fn clocks_drop_unused_hours() {
        assert_eq!(format_clock(23.6), "0:24");
        assert_eq!(format_clock(60.0), "1:00");
        assert_eq!(format_clock(3_723.0), "1:02:03");
        assert_eq!(format_length(14.04), "14.0 s");
    }

    #[test]
    fn names_lose_only_real_extensions() {
        assert_eq!(display_name("Open water.mp4"), "Open water");
        assert_eq!(display_name("take 2.final.MOV"), "take 2.final");
        assert_eq!(display_name("Interview 12.10"), "Interview 12.10");
        assert_eq!(display_name(".hidden"), ".hidden");
        assert_eq!(display_name("Lighthouse"), "Lighthouse");
    }
}
