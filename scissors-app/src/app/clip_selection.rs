use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::{Context, ConversionConfig, ScissorsRoot, Window};

#[derive(Default)]
pub(super) struct ClipSelection {
    active: Option<String>,
    anchor: Option<String>,
    ids: HashSet<String>,
}

impl ClipSelection {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

type SettingUpdate = Rc<dyn Fn(&mut ConversionConfig) -> bool>;

#[derive(Default)]
pub(super) struct ClipSettingsQueue {
    order: VecDeque<String>,
    pending: HashMap<String, Vec<SettingUpdate>>,
    frame_scheduled: bool,
}

impl ClipSettingsQueue {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    fn push(&mut self, id: String, update: &SettingUpdate) {
        self.pending
            .entry(id.clone())
            .or_insert_with(|| {
                self.order.push_back(id);
                Vec::new()
            })
            .push(Rc::clone(update));
    }

    fn take(&mut self, id: &str) -> Option<Vec<SettingUpdate>> {
        let updates = self.pending.remove(id)?;
        self.order.retain(|queued| queued != id);
        Some(updates)
    }

    fn drain(&mut self, limit: usize) -> Vec<(String, Vec<SettingUpdate>)> {
        self.order
            .drain(..limit.min(self.order.len()))
            .filter_map(|id| self.pending.remove(&id).map(|updates| (id, updates)))
            .collect()
    }
}

impl ScissorsRoot {
    pub(super) fn has_multi_clip_selection(&self) -> bool {
        let selection = &self.project.clip_selection;
        selection.active.as_deref() == self.file_queue.selected_file_id()
            && self
                .project
                .clips
                .iter()
                .filter(|clip| selection.ids.contains(&clip.id))
                .nth(1)
                .is_some()
    }

    pub(super) fn selected_project_clip_ids(&self) -> HashSet<String> {
        let active = self.file_queue.selected_file_id();
        let selection = &self.project.clip_selection;
        self.project
            .clips
            .iter()
            .filter(|clip| {
                active == Some(clip.id.as_str())
                    || (selection.active.as_deref() == active && selection.ids.contains(&clip.id))
            })
            .map(|clip| clip.id.clone())
            .collect()
    }

    fn clips_in_timeline_order(&self) -> Vec<String> {
        let tracks = self.project.tracks.display_order();
        let mut clips: Vec<_> = self.project.clips.iter().collect();
        clips.sort_by_key(|clip| {
            (
                tracks.iter().position(|track| *track == clip.track),
                clip.offset_millis,
            )
        });
        clips.into_iter().map(|clip| clip.id.clone()).collect()
    }

    pub(super) fn select_project_clip_with_modifiers(
        &mut self,
        id: &str,
        modifiers: gpui::Modifiers,
    ) -> bool {
        if self.is_processing || !self.project.clips.iter().any(|clip| clip.id == id) {
            return false;
        }
        let toggle = modifiers.control || modifiers.secondary();
        if !modifiers.shift && !toggle {
            return self.select_project_clip(id);
        }

        let mut ids = self.selected_project_clip_ids();
        let active = self.file_queue.selected_file_id();
        let selection = &self.project.clip_selection;
        let mut anchor = (selection.active.as_deref() == active)
            .then(|| selection.anchor.clone())
            .flatten()
            .or_else(|| active.map(str::to_string));
        let ordered = self.clips_in_timeline_order();

        let next_active = if modifiers.shift {
            let end = ordered
                .iter()
                .position(|clip| clip == id)
                .unwrap_or_default();
            let start = ordered
                .iter()
                .position(|clip| Some(clip) == anchor.as_ref())
                .unwrap_or(end);
            anchor = Some(ordered[start].clone());
            if !toggle {
                ids.clear();
            }
            ids.extend(ordered[start.min(end)..=start.max(end)].iter().cloned());
            Some(id.to_string())
        } else {
            anchor = Some(id.to_string());
            if ids.remove(id) {
                active
                    .filter(|active| ids.contains(*active))
                    .map(str::to_string)
                    .or_else(|| ordered.into_iter().find(|clip| ids.contains(clip)))
            } else {
                ids.insert(id.to_string());
                Some(id.to_string())
            }
        };
        self.set_project_clip_selection(ids, next_active, anchor);
        true
    }

    pub(super) fn select_all_project_clips(&mut self) -> bool {
        if self.is_processing || self.project.clips.is_empty() {
            return false;
        }
        let ids: HashSet<_> = self
            .project
            .clips
            .iter()
            .map(|clip| clip.id.clone())
            .collect();
        let active = self
            .file_queue
            .selected_file_id()
            .filter(|id| ids.contains(*id))
            .map(str::to_string)
            .or_else(|| self.clips_in_timeline_order().into_iter().next());
        self.set_project_clip_selection(ids, active.clone(), active);
        true
    }

    pub(super) fn clear_project_clip_selection(&mut self) -> bool {
        let active = self.file_queue.selected_file_id();
        if self.is_processing
            || !self
                .project
                .clips
                .iter()
                .any(|clip| active == Some(clip.id.as_str()))
        {
            return false;
        }
        self.project.clip_selection.clear();
        self.file_queue.select_file(None);
        true
    }

    pub(super) fn select_project_clip_area<'a>(
        &mut self,
        clips: impl Iterator<Item = &'a String>,
        additive: bool,
    ) {
        if self.is_processing {
            return;
        }
        let mut ids = if additive {
            self.selected_project_clip_ids()
        } else {
            HashSet::new()
        };
        ids.extend(clips.cloned());
        let active = self
            .file_queue
            .selected_file_id()
            .filter(|id| ids.contains(*id))
            .map(str::to_string)
            .or_else(|| {
                self.clips_in_timeline_order()
                    .into_iter()
                    .find(|id| ids.contains(id))
            });
        self.set_project_clip_selection(ids, active.clone(), active);
    }

    fn set_project_clip_selection(
        &mut self,
        ids: HashSet<String>,
        active: Option<String>,
        anchor: Option<String>,
    ) {
        let active = if active
            .as_deref()
            .is_some_and(|id| self.project_clip_locked(id))
        {
            self.clips_in_timeline_order()
                .into_iter()
                .find(|id| ids.contains(id) && !self.project_clip_locked(id))
                .or(active)
        } else {
            active
        };
        if let Some(id) = active.as_deref() {
            if self.file_queue.selected_file_id() != Some(id) {
                self.focus_project_clip(id);
            }
        } else {
            self.file_queue.select_file(None);
        }
        self.project.clip_selection = ClipSelection {
            active,
            anchor,
            ids,
        };
    }

    pub(super) fn update_clip_selection_settings(
        &mut self,
        update: impl Fn(&mut ConversionConfig) -> bool + 'static,
    ) -> bool {
        let Some(target) = self.settings_target() else {
            return false;
        };
        let super::EditTarget::Clip(active) = &target else {
            return self.update_config(&target, update);
        };
        if self.edit_target_locked(&target) {
            return false;
        }

        let caught_up = self.apply_pending_settings_for_clip(active);
        let changed = self
            .timeline_editor_for_settings()
            .settings(active, &update)
            || caught_up;
        let selection = &self.project.clip_selection;
        if selection.active.as_deref() != Some(active) || selection.ids.len() < 2 {
            return changed;
        }

        let update: SettingUpdate = Rc::new(update);
        let mut queued = false;
        for clip in self.project.clips.iter() {
            if clip.id != *active
                && selection.ids.contains(&clip.id)
                && !self.project.tracks[clip.track].locked
            {
                self.project.clip_settings.push(clip.id.clone(), &update);
                queued = true;
            }
        }
        // With a saved review, a shortcut may act on any selected clip before
        // the next frame. Finish the batch before returning control to it.
        if queued && (self.project.cleanup.follows_v1() || self.project.livestream.follows_v1()) {
            self.flush_clip_settings();
        }
        changed || queued
    }

    pub(super) fn apply_pending_settings_for_clip(&mut self, id: &str) -> bool {
        let Some(updates) = self.project.clip_settings.take(id) else {
            return false;
        };
        self.apply_queued_clip_settings([(id.to_string(), updates)])
    }

    fn apply_queued_clip_settings(
        &mut self,
        clips: impl IntoIterator<Item = (String, Vec<SettingUpdate>)>,
    ) -> bool {
        self.timeline_editor_for_settings()
            .settings_batch(clips.into_iter().map(|(id, updates)| {
                (
                    id,
                    move |config: &mut ConversionConfig,
                          metadata: Option<&super::SourceMetadata>| {
                        let mut changed = false;
                        for update in updates {
                            let mut next = config.clone();
                            if update(&mut next) {
                                *config = next;
                                changed = true;
                            }
                        }
                        if changed {
                            crate::settings::normalize_clip_config(config, metadata);
                        }
                        changed
                    },
                )
            }))
    }

    fn process_clip_settings(&mut self, limit: usize) -> bool {
        let clips = self.project.clip_settings.drain(limit);
        if clips.is_empty() {
            return false;
        }
        self.apply_queued_clip_settings(clips);
        true
    }

    pub(super) fn flush_clip_settings(&mut self) {
        self.process_clip_settings(usize::MAX);
    }

    pub(super) fn schedule_clip_settings(&mut self, window: &Window, cx: &Context<Self>) {
        const UPDATES_PER_FRAME: usize = 16;
        let queue = &mut self.project.clip_settings;
        if queue.is_empty() || queue.frame_scheduled {
            return;
        }
        queue.frame_scheduled = true;
        let root = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            root.update(cx, |root, cx| {
                root.project.clip_settings.frame_scheduled = false;
                if root.process_clip_settings(UPDATES_PER_FRAME) {
                    cx.notify();
                }
            })
            .ok();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{EditTarget, ScissorsTextInputKind};
    use crate::settings::apply_audio_volume;

    #[test]
    fn select_all_keeps_locked_clips_selected_and_edits_only_unlocked_clips() {
        let mut root = crate::app::project::tests::project();
        assert!(root.add_library_clip_on_track("source", 0, 0));
        assert!(root.add_project_track(super::super::project_tracks::TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 0, 2));
        let editable = root.project.clips[0].id.clone();
        let locked = root.project.clips[1].id.clone();
        root.project.tracks[2].locked = true;
        assert!(root.select_project_clip(&locked));

        assert!(root.select_all_project_clips());
        assert_eq!(root.selected_project_clip_ids().len(), 2);
        assert_eq!(root.file_queue.selected_file_id(), Some(editable.as_str()));
        assert!(root.update_clip_selection_settings(|config| apply_audio_volume(config, 37)));
        root.flush_clip_settings();

        assert_eq!(
            root.file_queue
                .file_by_id(&editable)
                .unwrap()
                .config
                .audio_volume,
            37
        );
        assert_ne!(
            root.file_queue
                .file_by_id(&locked)
                .unwrap()
                .config
                .audio_volume,
            37
        );
    }

    #[test]
    fn large_selection_batches_edits_and_preserves_each_clips_other_settings() {
        let mut root = crate::app::project::tests::project();
        for offset in 0..105 {
            assert!(root.add_library_clip_on_track("source", offset * 10_000, 0));
        }
        let first = root.project.clips[0].id.clone();
        let active = root.project.clips[104].id.clone();
        root.update_config(&EditTarget::Clip(first.clone()), |config| {
            config.audio_normalize = true;
            true
        });
        root.select_project_clip(&active);
        assert!(root.select_all_project_clips());

        assert!(root.update_clip_selection_settings(|config| apply_audio_volume(config, 37)));
        assert!(root.update_clip_selection_settings(|config| apply_audio_volume(config, 48)));
        root.write_text_input_value(ScissorsTextInputKind::MetadataTitle, "Selected clips");
        let volume = |root: &ScissorsRoot, id: &str| {
            root.file_queue.file_by_id(id).unwrap().config.audio_volume
        };
        assert_eq!(volume(&root, &active), 48);
        assert_ne!(volume(&root, &first), 48);
        assert!(root.process_clip_settings(16));
        assert_eq!(volume(&root, &first), 48);
        assert_eq!(root.project.clip_settings.order.len(), 88);
        root.select_project_clip(&first);
        root.write_text_input_value(ScissorsTextInputKind::MetadataTitle, "First clip");
        root.flush_clip_settings();

        assert!(root.project.clip_settings.is_empty());
        assert!(
            root.project
                .clips
                .iter()
                .all(|clip| volume(&root, &clip.id) == 48)
        );
        assert!(
            root.file_queue
                .file_by_id(&first)
                .unwrap()
                .config
                .audio_normalize
        );
        assert_eq!(
            root.file_queue
                .file_by_id(&active)
                .unwrap()
                .config
                .metadata
                .title,
            Some("Selected clips".to_string())
        );
    }
}
