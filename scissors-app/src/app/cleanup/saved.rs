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
    /// Scan-time layout, in V1 order. While scanning, the ids index the project's saved clips;
    /// a review refits onto the current V1, so its ids only number the scanned clips.
    track: Vec<MainClip<usize>>,
    /// Current project clip indices, including pieces created after scanning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Vec<usize>>,
    vocabulary: String,
    rules: Rules,
    /// What the user kept before this scan. Clips index the project's saved clips, where those
    /// still exist.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept<Option<usize>>>,
    stage: SavedStage,
}

/// Where the user was in the review.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct SavedPlace {
    screen: Screen,
    group: Option<Group>,
    /// The group the one by one review was opened from.
    queue: Option<Group>,
    zoom: Zoom,
    finished: bool,
    join: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedStage {
    Scan {
        transcribes: bool,
        clips: Vec<Arc<ClipScan>>,
        /// The user stopped it, rather than Scissors closing while it ran.
        #[serde(default)]
        paused: bool,
    },
    Review {
        /// Shared with the session so autosave doesn't copy a long transcript.
        audio: Arc<[Audio]>,
        transcribed: bool,
        notice: Option<String>,
        /// The user's decisions. Older projects saved every one ever made, in order.
        #[serde(rename = "history")]
        decisions: Vec<(DecisionKey, Fate)>,
        /// Unsure suggestions the user has listened to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        heard: Vec<DecisionKey>,
        /// Source ranges the user dragged suggestions' edges to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<(DecisionKey, (f64, f64))>,
        current: Option<DecisionKey>,
        show: Show,
        #[serde(default)]
        place: SavedPlace,
    },
}

impl Cleanup {
    pub(in crate::app) fn saved_cleanup<'a>(
        &self,
        clips: impl Iterator<Item = &'a ClipPlacement>,
    ) -> Option<SavedCleanup> {
        // While the next scan is only being set up, what it would replace is still there.
        let (stage, selection, rules) = match (&self.stage, &self.previous) {
            (Stage::Setup, None) => return None,
            (Stage::Setup, Some(previous)) => {
                (&previous.stage, &previous.selection, &previous.rules)
            }
            (stage, _) => (stage, &self.selection, &self.rules),
        };
        let indices: HashMap<_, _> = clips
            .enumerate()
            .map(|(index, clip)| (clip.id.as_str(), index))
            .collect();
        let selection = || {
            selection.as_ref().map(|selected| {
                let mut indices: Vec<_> = selected
                    .iter()
                    .filter_map(|id| indices.get(id.as_str()).copied())
                    .collect();
                indices.sort_unstable();
                indices
            })
        };
        let layout = |track: &[MainClip]| {
            track
                .iter()
                .map(|clip| Some(clip.with_id(*indices.get(clip.id.as_str())?)))
                .collect::<Option<Vec<_>>>()
        };
        let scan = |checkpoint: &Checkpoint, paused: bool| {
            Some(SavedCleanup {
                track: layout(&checkpoint.track)?,
                selection: selection(),
                vocabulary: checkpoint.vocabulary.clone(),
                rules: rules.clone(),
                kept: self
                    .kept
                    .iter()
                    .map(|kept| Kept {
                        clip: indices.get(kept.clip.as_str()).copied(),
                        path: kept.path.clone(),
                        range: kept.range,
                    })
                    .collect(),
                stage: SavedStage::Scan {
                    transcribes: checkpoint.transcribes,
                    clips: checkpoint.clips.clone(),
                    paused,
                },
            })
        };
        match stage {
            Stage::Setup => None,
            Stage::Scanning(progress) => scan(progress.lock().ok()?.checkpoint.as_deref()?, false),
            Stage::Paused(checkpoint) => scan(checkpoint, !self.interrupted),
            Stage::Reviewing(review) => {
                let session = &review.session;
                Some(SavedCleanup {
                    selection: selection(),
                    track: session
                        .scanned
                        .iter()
                        .enumerate()
                        .map(|(index, clip)| clip.with_id(index))
                        .collect(),
                    vocabulary: session.vocabulary.clone(),
                    rules: rules.clone(),
                    kept: Vec::new(),
                    stage: SavedStage::Review {
                        audio: session.scanned_audio.clone(),
                        transcribed: session.transcribed,
                        notice: review.notice.clone(),
                        decisions: session.decisions(),
                        heard: session.heard(),
                        edges: session.edges(),
                        current: review.current_key(),
                        show: review.show,
                        place: SavedPlace {
                            screen: review.screen,
                            group: review.group.clone(),
                            queue: review.queue.clone(),
                            zoom: review.zoom,
                            finished: review.finished,
                            join: review.join,
                        },
                    },
                })
            }
        }
    }
}

impl SavedCleanup {
    pub(in crate::app) fn restore(self, clips: &[project::ClipState]) -> Option<Cleanup> {
        if self.track.is_empty()
            || self.rules.threshold >= THRESHOLDS.len()
            || self
                .track
                .iter()
                .any(|clip| !(0.5..=20.0).contains(&clip.speed))
        {
            return None;
        }
        let selection = match self.selection {
            Some(indices) => Some(
                indices
                    .into_iter()
                    .map(|index| Some(clips.get(index)?.placement.id.clone()))
                    .collect::<Option<HashSet<_>>>()?,
            ),
            None => None,
        };
        let kept = self
            .kept
            .into_iter()
            .map(|kept| Kept {
                clip: kept
                    .clip
                    .and_then(|index| clips.get(index))
                    .map_or_else(String::new, |clip| clip.placement.id.clone()),
                path: kept.path,
                range: kept.range,
            })
            .collect();
        let mut interrupted = false;
        let stage = match self.stage {
            SavedStage::Scan {
                transcribes,
                clips: scans,
                paused,
            } if scans.len() == self.track.len() => {
                let track = self
                    .track
                    .iter()
                    .map(|clip| Some(clip.with_id(clips.get(clip.id)?.placement.id.clone())))
                    .collect::<Option<Vec<_>>>()?;
                interrupted = !paused;
                // Opening a project must not launch FFmpeg or Whisper on its own.
                Stage::Paused(Arc::new(Checkpoint {
                    track: track.into(),
                    vocabulary: self.vocabulary,
                    transcribes,
                    clips: scans,
                }))
            }
            SavedStage::Review {
                audio,
                transcribed,
                notice,
                decisions,
                heard,
                edges,
                current,
                show,
                place,
            } if audio.len() == self.track.len() => {
                // The editor refits the review onto V1 once its clips have loaded.
                let track = self
                    .track
                    .iter()
                    .enumerate()
                    .map(|(index, clip)| clip.with_id(format!("scanned-{index}")))
                    .collect();
                let mut session = Session::new(track, audio, transcribed, &self.vocabulary);
                for (key, fate) in decisions {
                    if key.clip < session.scanned.len() {
                        session.decide(key, Some(fate));
                    }
                }
                for key in heard {
                    session.hear(key);
                }
                for (key, range) in edges {
                    session.restore_edges(key, range);
                }
                let current = current
                    .and_then(|key| session.entries.iter().position(|entry| entry.key == key));
                let mut review = Review::new(session, notice, current, show);
                review.screen = place.screen;
                review.group = place.group.or(review.group);
                review.queue = place.queue;
                review.zoom = place.zoom;
                review.finished = place.finished;
                review.join = place.join;
                Stage::Reviewing(Box::new(review))
            }
            _ => return None,
        };
        Some(Cleanup {
            stage,
            selection,
            rules: self.rules,
            kept,
            interrupted,
            ..Cleanup::default()
        })
    }
}
