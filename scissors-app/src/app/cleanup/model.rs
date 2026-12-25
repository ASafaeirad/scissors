//! Keep results in source time. Resolve project positions against the V1 layout
//! captured before applying any of the reviewed cuts.
use super::super::project::ClipPlacement;
use scissors_core::{clip_time, types::TimelineSource};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct MainClip<Id = String> {
    pub id: Id,
    pub path: String,
    pub stream: Option<u32>,
    pub offset: u64,
    /// The preceding V1 clip is outside this scan. Preserve the entire interval.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_gap: bool,
    pub length: u64,
    pub speed: f64,
    pub ranges: Vec<(f64, f64)>,
}

impl<Id> MainClip<Id> {
    /// Project files refer to clip positions. The editor assigns fresh ids on every load.
    pub(in crate::app) fn with_id<T>(&self, id: T) -> MainClip<T> {
        MainClip {
            id,
            path: self.path.clone(),
            stream: self.stream,
            offset: self.offset,
            skip_gap: self.skip_gap,
            length: self.length,
            speed: self.speed,
            ranges: self.ranges.clone(),
        }
    }
}

pub(in crate::app) fn main_track(
    clips: &[(ClipPlacement, TimelineSource)],
    primary: usize,
) -> Vec<MainClip> {
    let mut track: Vec<_> = clips
        .iter()
        .filter(|(clip, _)| clip.track == primary)
        .map(|(clip, source)| MainClip {
            id: clip.id.clone(),
            path: source.path.clone(),
            stream: source
                .config
                .selected_audio_tracks
                .first()
                .copied()
                .filter(|_| !source.muted && source.kind == "video"),
            offset: source.offset_millis,
            skip_gap: false,
            length: clip_time::duration_millis(source),
            speed: source.speed,
            ranges: clip_time::retained_ranges(source),
        })
        .collect();
    track.sort_by_key(|clip| clip.offset);
    track
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum AudioKind {
    Pause,
    Filler(String),
    Hesitation,
    Restart(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Finding {
    /// Empty timeline space immediately before this clip.
    Gap,
    /// Source seconds, before retiming.
    Audio {
        start: f64,
        end: f64,
        kind: AudioKind,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Suggestion {
    pub clip: String,
    pub finding: Finding,
}

const fn seconds(ms: u64) -> f64 {
    Duration::from_millis(ms).as_secs_f64()
}

impl Suggestion {
    pub(in crate::app) fn position(&self, track: &[MainClip]) -> Option<(f64, f64)> {
        let index = track.iter().position(|clip| clip.id == self.clip)?;
        let clip = &track[index];
        let offset = seconds(clip.offset);
        match self.finding {
            Finding::Gap => {
                let start = gap_start(track, index);
                (start < clip.offset).then(|| (seconds(start), offset))
            }
            Finding::Audio { start, end, .. } => {
                let mut elapsed = 0.0;
                for &(from, to) in &clip.ranges {
                    if start >= from && end <= to && start < end {
                        return Some((
                            offset + (elapsed + start - from) / clip.speed,
                            offset + (elapsed + end - from) / clip.speed,
                        ));
                    }
                    elapsed += to - from;
                }
                None
            }
        }
    }
}

pub(in crate::app) fn gap_start(track: &[MainClip], index: usize) -> u64 {
    if track[index].skip_gap {
        return track[index].offset;
    }
    index
        .checked_sub(1)
        .map_or(0, |i| track[i].offset.saturating_add(track[i].length))
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// How sure the recognizer was, `0.0..=1.0`. Absent in transcripts from before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f32>,
}

/// Treat Arabic keyboard forms, diacritics, capitals and spacing variants as equivalent.
/// Retain word boundaries at both ends of a match.
pub(in crate::app) fn normalize(text: &str) -> String {
    let value: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'ي' | 'ى' => Some('ی'),
            'ك' => Some('ک'),
            'آ' | 'أ' | 'إ' => Some('ا'),
            '\u{064b}'..='\u{065f}' | '\u{0670}' | 'ـ' => None,
            _ if c.is_alphabetic() => Some(c),
            _ => None,
        })
        .collect();
    if value == "ok" || value == "okay" {
        return "اوکی".into();
    }
    if value.trim_end_matches('ه') == "ع" && value.ends_with('ه') {
        return "عه".into();
    }
    let sound = value.trim_start_matches('ا');
    if value.chars().count() > 2 {
        if sound.is_empty() {
            return "اا".into();
        }
        if sound.chars().all(|c| c == 'م') {
            return if value.starts_with('ا') {
                "امم"
            } else {
                "مم"
            }
            .into();
        }
        if value.starts_with('ا') && sound.chars().all(|c| c == 'ه') {
            return "اه".into();
        }
    }
    value
}

/// What ends one phrase and starts the next in the saved list.
pub(super) const SEPARATORS: [char; 5] = [',', '،', '؛', ';', '\n'];

/// How the saved list joins its phrases.
pub(super) const SEPARATOR: &str = "، ";

pub(super) fn phrases(list: &str) -> Vec<String> {
    list.split(SEPARATORS)
        .map(str::trim)
        .filter(|text| is_phrase(text))
        .map(str::to_owned)
        .collect()
}

/// Whether the matcher can use this text: it still has letters once normalized.
pub(super) fn is_phrase(text: &str) -> bool {
    !normalize(text).is_empty()
}

/// Whether `list` already holds `phrase`, treating keyboard and spacing variants as the same
/// word, the way matching does.
pub(super) fn holds_phrase(list: &str, phrase: &str) -> bool {
    let candidate = normalize(phrase);
    !candidate.is_empty()
        && phrases(list)
            .iter()
            .any(|word| normalize(word) == candidate)
}

type Interval = (f64, f64, AudioKind);

// Whisper sometimes preserves both attempts, e.g. «ای این» or «از دو از دولاپر».
// Only offer the incomplete first attempt, never the word that completes it.
fn restart(words: &[Word], tokens: &[String]) -> Option<Interval> {
    let count = if tokens.len() >= 4 && tokens[0] == tokens[2] && !tokens[0].is_empty() {
        2
    } else {
        1
    };
    let complete = tokens.get(2 * count - 1)?;
    let prefix = &tokens[count - 1];
    let last = &words[count - 1];
    let suffix = complete.strip_prefix(prefix)?;
    if prefix.chars().count() < 2
        || suffix.is_empty()
        // Short standalone words often start the next word too («من منطقی»).
        || (count == 1 && prefix.chars().count() == 2 && suffix.chars().count() > 1)
        || !(0.05..=0.35).contains(&(last.end - last.start))
        || !(0.05..=0.65).contains(&(last.end - words[0].start))
        || words[..2 * count]
            .windows(2)
            .any(|pair| !(0.0..=0.15).contains(&(pair[1].start - pair[0].end)))
    {
        return None;
    }
    Some((
        words[0].start,
        last.end,
        AudioKind::Restart(tokens[..count].join(" ")),
    ))
}

fn speech_ranges(audio: &Audio, phrases: &[String], clip: &MainClip, base: f64) -> Vec<Interval> {
    if phrases.is_empty() {
        return Vec::new();
    }
    let keys: Vec<_> = phrases.iter().map(|text| normalize(text)).collect();
    let tokens: Vec<_> = audio
        .words
        .iter()
        .map(|word| normalize(&word.text))
        .collect();
    let mut ranges = Vec::new();
    for (i, first) in audio.words.iter().enumerate() {
        let mut key = String::new();
        let mut matched = None;
        for (j, token) in tokens.iter().enumerate().skip(i) {
            let word = &audio.words[j];
            if token.is_empty() || (j > i && word.start - audio.words[j - 1].end > 0.35) {
                break;
            }
            key.push_str(token);
            if !keys.iter().any(|phrase| phrase.starts_with(&key)) {
                break;
            }
            if let Some(k) = keys.iter().position(|phrase| *phrase == key)
                && clip.ranges.iter().any(|&(from, to)| {
                    millis(base + first.start) >= from && millis(base + word.end) <= to
                })
            {
                // Alignments often include silence before speech resumes.
                let mut start = first.start;
                let mut end = word.end;
                let next = audio.pauses.partition_point(|&(_, right)| right <= start);
                for &(left, right) in &audio.pauses[next..] {
                    if left >= end {
                        break;
                    }
                    if left <= start && start < right {
                        start = right;
                    }
                    if left < end && end <= right {
                        end = left;
                    }
                    if start < left && right < end && right - left >= 0.5 * clip.speed {
                        end = start;
                        break;
                    }
                }
                let count = u32::try_from(j - i + 1).unwrap_or(u32::MAX);
                if (0.05..=1.5 * f64::from(count)).contains(&(end - start)) {
                    matched = Some((start, end, AudioKind::Filler(phrases[k].clone())));
                }
            }
        }
        // Prefer a whole phrase to a shorter prefix or a nested match.
        if let Some(item) = matched
            && ranges
                .last()
                .is_none_or(|previous: &Interval| previous.1 <= item.0)
        {
            ranges.push(item);
        }
    }
    let fillers = ranges.len();
    let overlaps_filler = |ranges: &[Interval], start, end| {
        let i = ranges[..fillers].partition_point(|item| item.1 <= start);
        i < fillers && ranges[i].0 < end
    };
    for i in 0..tokens.len() {
        if let Some(item) = restart(&audio.words[i..], &tokens[i..])
            && !overlaps_filler(&ranges, item.0, item.1)
        {
            ranges.push(item);
        }
    }
    // A brief isolated sound can be missing from the transcript entirely.
    // Keep this heuristic opt-in through the user's hesitation vocabulary.
    if keys.iter().any(|key| matches!(key.as_str(), "عه" | "ا")) {
        let mut previous_isolated = false;
        for &[(before, start), (end, after)] in audio.pauses.array_windows() {
            let duration = end - start;
            let isolated =
                start - before >= 0.5 && after - end >= 0.2 && (0.10..=0.48).contains(&duration);
            // A second brief sound may follow a stranded conjunction («و عه»).
            let follow_up = previous_isolated && (0.1..=0.28).contains(&duration);
            if (isolated || follow_up) && !overlaps_filler(&ranges, start, end) {
                ranges.push((start, end, AudioKind::Hesitation));
            }
            previous_isolated = isolated;
        }
    }
    ranges
}

fn millis(time: f64) -> f64 {
    (time * 1000.0).round() / 1000.0
}

/// Times from the decoder are relative to the beginning of the extracted audio.
pub(super) fn suggestions(
    track: &[MainClip],
    audio: &[Audio],
    phrases: &[String],
) -> Vec<Suggestion> {
    let mut results = Vec::new();
    for (index, (clip, audio)) in track.iter().zip(audio).enumerate() {
        if clip.offset > gap_start(track, index) {
            results.push(Suggestion {
                clip: clip.id.clone(),
                finding: Finding::Gap,
            });
        }
        let Some(&(base, _)) = clip.ranges.first() else {
            continue;
        };
        let mut items = Vec::new();
        let speech = speech_ranges(audio, phrases, clip, base);
        // Keep 80 ms of breathing room on either side of pauses of at least 0.5 s.
        for &(from, to) in &clip.ranges {
            for &(start, end) in &audio.pauses {
                let start = (base + start).max(from);
                let end = (base + end).min(to);
                if end - start >= 0.5 * clip.speed {
                    items.push((
                        millis(0.08_f64.mul_add(clip.speed, start)),
                        millis(0.08_f64.mul_add(-clip.speed, end)),
                        AudioKind::Pause,
                    ));
                }
            }
            for (start, end, kind) in &speech {
                let start = millis(base + start);
                let end = millis(base + end);
                if start >= from && end <= to {
                    items.push((start, end, kind.clone()));
                }
            }
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut previous = 0.0;
        for (start, end, kind) in items {
            if start < previous || (end - start) / clip.speed > seconds(clip.length) - 0.05 {
                continue;
            }
            previous = end;
            results.push(Suggestion {
                clip: clip.id.clone(),
                finding: Finding::Audio { start, end, kind },
            });
        }
    }
    results
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct Audio {
    pub pauses: Vec<(f64, f64)>,
    pub words: Vec<Word>,
}
