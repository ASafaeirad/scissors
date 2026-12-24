//! What a project file keeps of a livestream edit: what the scan found and everything the user
//! decided. A scan that was still running comes back stopped and never starts by itself.
use super::super::project::ClipState;
use super::{
    Edit, Ended, Job, Layout, Livestream, MainClip, Place, Screen,
    model::{Cut, Fix, Id, Section, Term},
    scan::Notes,
};
use crate::app::{cleanup::model::Word, project::ClipPlacement};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app) struct SavedLivestream {
    /// The scanned clips. Ids index the project's saved clips, where those still exist.
    clips: Vec<MainClip<Option<usize>>>,
    /// (current project clip index, original scanned placement index)
    #[serde(default)]
    descendants: Vec<(usize, usize)>,
    #[serde(default)]
    applied_speed: Option<f64>,
    vocabulary: Vec<String>,
    notes: Notes,
    words: Arc<Vec<Word>>,
    #[serde(default)]
    fixes: Arc<Vec<Fix>>,
    #[serde(default)]
    terms: Vec<Term>,
    sections: Vec<Section>,
    cuts: Vec<Cut>,
    pending: Vec<(f64, f64)>,
    #[serde(default)]
    paused: bool,
    // The user's choices
    /// Terms of this project.
    #[serde(default)]
    own_terms: Vec<String>,
    #[serde(default)]
    goal: Option<usize>,
    #[serde(default)]
    speed: Option<f64>,
    #[serde(default)]
    fade: bool,
    #[serde(default)]
    place: SavedPlace,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct SavedPlace {
    screen: SavedScreen,
    zoom: super::Zoom,
    filter: super::Filter,
    list: super::Filter,
    time: Option<f64>,
    section: Id,
    cut: Option<Id>,
    term: Option<Id>,
    join: usize,
    /// The summary of the section was shown.
    finished: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedScreen {
    #[default]
    Scan,
    Words,
    Sections,
    Review,
    Draft,
}

impl Livestream {
    pub(in crate::app) fn saved<'a>(
        &self,
        clips: impl Iterator<Item = &'a ClipPlacement>,
    ) -> Option<SavedLivestream> {
        let job = self.job.as_ref()?;
        let indices: HashMap<_, _> = clips
            .enumerate()
            .map(|(index, clip)| (clip.id.as_str(), index))
            .collect();
        let edit = &job.edit;
        let Place {
            screen,
            section,
            cut,
            term,
            join,
        } = self.place;
        let mut descendants: Vec<_> = job
            .layout
            .descendants
            .iter()
            .filter_map(|(child, parent)| {
                Some((
                    *indices.get(child.as_str())?,
                    job.layout
                        .clips
                        .iter()
                        .position(|clip| &clip.id == parent)?,
                ))
            })
            .collect();
        descendants.sort_unstable();
        Some(SavedLivestream {
            descendants,
            applied_speed: self.applied_speed,
            clips: job
                .layout
                .clips
                .iter()
                .map(|clip| clip.with_id(indices.get(clip.id.as_str()).copied()))
                .collect(),
            vocabulary: job.vocabulary.clone(),
            notes: job.notes.clone(),
            words: edit.words.clone(),
            fixes: edit.fixes.clone(),
            terms: edit.terms.clone(),
            sections: edit.sections.clone(),
            cuts: edit.cuts.clone(),
            pending: edit.pending.clone(),
            paused: self.scanning.is_none() && self.ended == Ended::Paused,
            own_terms: self.terms.clone(),
            goal: self.goal,
            speed: self.speed,
            fade: self.fade,
            place: SavedPlace {
                zoom: self.zoom,
                filter: self.filter,
                list: self.list,
                time: self.resume_at,
                screen: match screen {
                    Screen::Setup | Screen::Scan => SavedScreen::Scan,
                    Screen::Words => SavedScreen::Words,
                    Screen::Sections => SavedScreen::Sections,
                    Screen::Review => SavedScreen::Review,
                    Screen::Draft => SavedScreen::Draft,
                },
                section,
                cut,
                term,
                join,
                finished: self.finished,
            },
        })
    }
}

impl SavedLivestream {
    pub(in crate::app) fn set_review_time(&mut self, time: f64) {
        if self.place.screen == SavedScreen::Review {
            self.place.time = Some(time);
        }
    }
    /// Whether every reference points at something that exists. The file can be edited by hand.
    fn valid(&self) -> bool {
        let words = self.words.len();
        let span = |&(from, to): &(usize, usize)| from < to && to <= words;
        let range = |start: f64, end: f64| start.is_finite() && end.is_finite() && start <= end;
        !self.clips.is_empty()
            && self.clips.iter().all(|clip| {
                (0.05..=20.0).contains(&clip.speed)
                    && !clip.ranges.is_empty()
                    && clip.ranges.iter().all(|&(from, to)| range(from, to))
            })
            && self.words.iter().all(|word| range(word.start, word.end))
            && self.fixes.iter().all(|fix| span(&fix.span))
            && self.notes.doubts.iter().all(|doubt| span(&doubt.span))
            && self
                .terms
                .iter()
                .all(|term| !term.spans.is_empty() && term.spans.iter().all(span))
            && self.sections.is_sorted_by(|a, b| a.start < b.start)
            && self
                .sections
                .iter()
                .all(|section| section.start.is_finite())
            && self.cuts.is_sorted_by(|a, b| a.start <= b.start)
            && self.cuts.iter().all(|cut| {
                let (from, to) = cut.range();
                range(cut.start, cut.end) && range(from, to)
            })
            && self.pending.iter().all(|&(from, to)| range(from, to))
    }

    pub(in crate::app) fn restore(self, clips: &[ClipState]) -> Option<Livestream> {
        if !self.valid() {
            return None;
        }
        let mut layout = Layout::new(
            self.clips
                .iter()
                .enumerate()
                .map(|(number, clip)| {
                    let now = clip.id.and_then(|index| clips.get(index));
                    // A clip that is gone keeps a name no other clip has.
                    clip.with_id(now.map_or_else(
                        || format!("scanned-{number}"),
                        |clip| clip.placement.id.clone(),
                    ))
                })
                .collect(),
        );
        for (child, source) in self.descendants {
            let child = &clips.get(child)?.placement.id;
            let source = &layout.clips.get(source)?.id;
            layout.descendants.insert(child.clone(), source.clone());
        }
        let mut edit = Edit {
            words: self.words,
            fixes: self.fixes,
            terms: self.terms,
            sections: self.sections,
            cuts: self.cuts,
            pending: self.pending,
            duration: layout.duration,
            ..Edit::default()
        };
        edit.expose_corrections();
        edit.reopen_disputed();
        edit.rebuild_lines();
        let place = self.place;
        Some(Livestream {
            job: Some(Job {
                layout: Arc::new(layout),
                vocabulary: self.vocabulary,
                notes: self.notes,
                edit,
            }),
            ended: if self.paused {
                Ended::Paused
            } else {
                Ended::Closed
            },
            terms: self.own_terms,
            goal: self.goal.filter(|&goal| goal < super::GOALS.len()),
            speed: self
                .speed
                .filter(|speed| (1.0..=super::FASTEST).contains(speed)),
            fade: self.fade,
            applied_speed: self
                .applied_speed
                .filter(|v| (1.0..=super::FASTEST).contains(v)),
            zoom: place.zoom,
            filter: place.filter,
            list: place.list,
            resume_at: place.time,
            finished: place.finished,
            place: Place {
                screen: match place.screen {
                    SavedScreen::Scan => Screen::Scan,
                    SavedScreen::Words => Screen::Words,
                    SavedScreen::Sections => Screen::Sections,
                    SavedScreen::Review => Screen::Review,
                    SavedScreen::Draft => Screen::Draft,
                },
                section: place.section,
                cut: place.cut,
                term: place.term,
                join: place.join,
            },
            ..Livestream::default()
        })
    }
}
