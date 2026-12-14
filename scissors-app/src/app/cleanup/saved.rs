//! Persist scan inputs and user decisions, not derived suggestions, playback or GPUI state.
use super::{
    model::Audio,
    review::{DecisionKey, Rules, THRESHOLDS},
    scan::{Checkpoint, ClipScan},
    *,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app) struct SavedCleanup {
    /// Scan-time layout, in V1 order, with indices into the project's saved clips.
    track: Vec<MainClip<usize>>,
    vocabulary: String,
    rules: Rules,
    stage: SavedStage,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedStage {
    Scan {
        transcribes: bool,
        clips: Vec<Arc<ClipScan>>,
    },
    Review {
        /// Shared with the session so autosave doesn't copy a long transcript.
        audio: Arc<[Audio]>,
        transcribed: bool,
        notice: Option<String>,
        history: Vec<(DecisionKey, Fate)>,
        /// Source ranges the user dragged suggestions' edges to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<(DecisionKey, (f64, f64))>,
        current: Option<DecisionKey>,
        show: Show,
        auto: bool,
    },
}

impl Cleanup {
    pub(in crate::app) fn saved_cleanup<'a>(
        &self,
        clips: impl Iterator<Item = &'a ClipPlacement>,
    ) -> Option<SavedCleanup> {
        if matches!(self.stage, Stage::Setup) {
            return None;
        }
        let indices: HashMap<_, _> = clips
            .enumerate()
            .map(|(index, clip)| (clip.id.as_str(), index))
            .collect();
        let layout = |track: &[MainClip]| {
            track
                .iter()
                .map(|clip| Some(clip.with_id(*indices.get(clip.id.as_str())?)))
                .collect::<Option<Vec<_>>>()
        };
        let scan = |checkpoint: &Checkpoint| {
            Some(SavedCleanup {
                track: layout(&checkpoint.track)?,
                vocabulary: checkpoint.vocabulary.clone(),
                rules: self.rules.clone(),
                stage: SavedStage::Scan {
                    transcribes: checkpoint.transcribes,
                    clips: checkpoint.clips.clone(),
                },
            })
        };
        match &self.stage {
            Stage::Setup => None,
            Stage::Scanning(progress) => scan(progress.lock().ok()?.checkpoint.as_deref()?),
            Stage::Paused(checkpoint) => scan(checkpoint),
            Stage::Reviewing(review) => {
                let session = &review.session;
                Some(SavedCleanup {
                    track: layout(&session.track)?,
                    vocabulary: session.vocabulary.clone(),
                    rules: self.rules.clone(),
                    stage: SavedStage::Review {
                        audio: session.audio.clone(),
                        transcribed: session.transcribed,
                        notice: review.notice.clone(),
                        history: session.history.clone(),
                        edges: session.edges(),
                        current: review.current.map(|index| session.entries[index].key),
                        show: review.show,
                        auto: review.auto,
                    },
                })
            }
        }
    }
}

impl SavedCleanup {
    pub(in crate::app) fn restore(self, clips: &[project::ClipState]) -> Option<Cleanup> {
        if self.track.is_empty()
            || self.track.len() > clips.len()
            || self.rules.threshold >= THRESHOLDS.len()
            || self
                .track
                .iter()
                .any(|clip| !(0.5..=20.0).contains(&clip.speed))
        {
            return None;
        }
        let track = self
            .track
            .iter()
            .map(|clip| Some(clip.with_id(clips.get(clip.id)?.placement.id.clone())))
            .collect::<Option<Vec<_>>>()?;
        let stage = match self.stage {
            SavedStage::Scan { transcribes, clips } if clips.len() == track.len() => {
                // Opening a project must not launch FFmpeg or Whisper on its own.
                Stage::Paused(Arc::new(Checkpoint {
                    track: track.into(),
                    vocabulary: self.vocabulary,
                    transcribes,
                    clips,
                }))
            }
            SavedStage::Review {
                audio,
                transcribed,
                notice,
                history,
                edges,
                current,
                show,
                auto,
            } if audio.len() == track.len() => {
                let mut session = Session::new(track, audio, transcribed, &self.vocabulary);
                for (key, fate) in history {
                    if key.clip < session.track.len() && fate != Fate::Off {
                        session.record(key, fate);
                    }
                }
                for (key, range) in edges {
                    session.restore_edges(key, range);
                }
                let current = current
                    .and_then(|key| session.entries.iter().position(|entry| entry.key == key));
                Stage::Reviewing(Box::new(Review::new(session, notice, current, show, auto)))
            }
            _ => return None,
        };
        Some(Cleanup {
            stage,
            rules: self.rules,
            ..Cleanup::default()
        })
    }
}
