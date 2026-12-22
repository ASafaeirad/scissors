//! Unlinking a video clip's sound into its own clip, and linking it back.
//!
//! The sound clip plays the audio of the same file, so nothing is rendered or copied. While a
//! clip is unlinked its own sound is muted and its audio settings live on the sound clip.
use super::{
    ClipPlacement, ClipState, ConversionConfig, SourceKind, TimelineEdit, TimelineEditor,
    TimelineSource, Track, TrackKind, clip_extent,
};
use crate::app::ScissorsRoot;
use crate::settings::DEFAULT_AUDIO_VOLUME;

/// The separate sound clip of an unlinked video clip.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct UnlinkedAudio {
    /// The sound clip's id. It can have been deleted since.
    pub(in crate::app) clip: String,
    /// Unlinking added the sound clip's track, so linking removes it once it is empty.
    pub(in crate::app) added_track: bool,
}

/// How a clip's picture and sound belong together.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum AudioLink {
    /// A video clip that plays its own sound.
    Linked,
    /// One half of an unlinked pair.
    Unlinked {
        video: String,
        /// `None` when the sound clip was deleted.
        sound: Option<String>,
        /// Both halves still cover the same stretch at the same speed.
        aligned: bool,
    },
}

impl AudioLink {
    /// Whether the picture and sound can become one clip again.
    pub(in crate::app) const fn can_link(&self) -> bool {
        match self {
            Self::Linked => false,
            Self::Unlinked { sound, aligned, .. } => sound.is_none() || *aligned,
        }
    }
}

fn aligned(video: &TimelineSource, sound: &TimelineSource) -> bool {
    let (video_start, video_length) = clip_extent(video);
    let (sound_start, sound_length) = clip_extent(sound);
    // Trims round through source time, so edges can differ by a millisecond.
    let close = |a: f64, b: f64| (a - b).abs() < 0.002;
    let trim = |source: &TimelineSource| {
        source
            .config
            .start_time
            .as_deref()
            .and_then(scissors_core::utils::parse_time)
            .unwrap_or(0.0)
    };
    close(video_start, sound_start)
        && close(video_length, sound_length)
        && close(trim(video), trim(sound))
        && close(video.speed, sound.speed)
}

/// The link state of clip `id`, or `None` for clips without a picture and sound pair.
pub(in crate::app) fn audio_link(
    clips: &[(ClipPlacement, TimelineSource)],
    id: &str,
) -> Option<AudioLink> {
    let (placement, source) = clips.iter().find(|(clip, _)| clip.id == id)?;
    let unlinked = |video: &(ClipPlacement, TimelineSource), sound: &str| {
        let sound = clips.iter().find(|(clip, _)| clip.id == sound);
        AudioLink::Unlinked {
            video: video.0.id.clone(),
            sound: sound.map(|(clip, _)| clip.id.clone()),
            aligned: sound.is_some_and(|(_, sound)| aligned(&video.1, sound)),
        }
    };
    match placement.kind {
        SourceKind::Image => None,
        SourceKind::Audio => clips
            .iter()
            .find(|(clip, _)| clip.unlinked.as_ref().is_some_and(|link| link.clip == id))
            .map(|video| unlinked(video, id)),
        SourceKind::Video => placement.unlinked.as_ref().map_or_else(
            || (!source.config.selected_audio_tracks.is_empty()).then_some(AudioLink::Linked),
            |link| Some(unlinked(&(placement.clone(), source.clone()), &link.clip)),
        ),
    }
}

/// Moves the settings of the Audio tab from one clip to another, leaving the defaults behind.
fn move_audio_settings(from: &mut ConversionConfig, to: &mut ConversionConfig) {
    to.audio_volume = std::mem::replace(&mut from.audio_volume, DEFAULT_AUDIO_VOLUME);
    to.audio_normalize = std::mem::take(&mut from.audio_normalize);
    to.audio_filters = std::mem::take(&mut from.audio_filters);
}

impl TimelineEditor<'_> {
    pub(super) fn unlink_audio(&mut self, id: &str) -> bool {
        let clips = self.project_timeline_clips();
        if self.is_processing
            || self.project_clip_locked(id)
            || audio_link(&clips, id) != Some(AudioLink::Linked)
        {
            return false;
        }
        let Some((video, source)) = clips.iter().find(|(clip, _)| clip.id == id) else {
            return false;
        };
        let (Some(mut file), Some(metadata)) = (
            self.file_queue.file_by_id(id).cloned(),
            self.source_metadata.metadata_for(id).cloned(),
        ) else {
            return false;
        };
        let (start, length) = clip_extent(source);
        // The first unlocked audio track that is free for the whole clip, or a new one.
        let free = (0..self.tracks.len()).find(|&index| {
            let track = self.tracks[index];
            track.kind == TrackKind::Audio
                && !track.locked
                && !clips.iter().any(|(clip, other)| {
                    let (other_start, other_length) = clip_extent(other);
                    clip.track == index
                        && other_start < start + length
                        && start < other_start + other_length
                })
        });
        let track = free.unwrap_or_else(|| {
            self.tracks.push(Track::new(TrackKind::Audio));
            self.tracks.len() - 1
        });

        file.id = self.next_file_id();
        let sound_id = file.id.clone();
        file.config.crop = None;
        file.config.overlay = None;
        if let Some(video_file) = self.file_queue.file_by_id_mut(id) {
            move_audio_settings(&mut video_file.config, &mut file.config);
        }
        let sound = ClipPlacement {
            id: sound_id.clone(),
            kind: SourceKind::Audio,
            track,
            muted: false,
            unlinked: None,
            ..video.clone()
        };
        let Some(index) = self.clips.iter().position(|clip| clip.id == id) else {
            return false;
        };
        let placement = self.clips.placement_mut(index);
        placement.muted = true;
        placement.unlinked = Some(UnlinkedAudio {
            clip: sound_id.clone(),
            added_track: free.is_none(),
        });
        self.clips.insert(
            self.clips.len(),
            ClipState {
                placement: sound,
                instance: file,
                metadata: Some(Box::new(metadata)),
            },
            self.file_queue,
            self.source_metadata,
        );
        self.file_queue.select_existing_file(&sound_id);
        true
    }

    /// Links the pair `id` belongs to. A deleted sound clip comes back as the video's own sound.
    pub(super) fn link_audio(&mut self, id: &str) -> bool {
        let clips = self.project_timeline_clips();
        let Some(link) = audio_link(&clips, id).filter(AudioLink::can_link) else {
            return false;
        };
        let AudioLink::Unlinked { video, sound, .. } = link else {
            return false;
        };
        if self.is_processing
            || self.project_clip_locked(&video)
            || sound
                .as_deref()
                .is_some_and(|id| self.project_clip_locked(id))
        {
            return false;
        }
        let Some(index) = self.clips.iter().position(|clip| clip.id == video) else {
            return false;
        };
        let placement = self.clips.placement_mut(index);
        placement.muted = false;
        let added_track = placement
            .unlinked
            .take()
            .is_some_and(|link| link.added_track);
        if let Some(sound) = sound {
            let track = self
                .clips
                .iter()
                .find(|clip| clip.id == sound)
                .map(|clip| clip.track);
            if let Some(mut file) = self.file_queue.file_by_id(&sound).cloned()
                && let Some(video_file) = self.file_queue.file_by_id_mut(&video)
            {
                move_audio_settings(&mut file.config, &mut video_file.config);
            }
            self.remove_instance(&sound);
            if let Some(track) = track
                && added_track
                && !self.clips.iter().any(|clip| clip.track == track)
            {
                self.remove_project_track(track);
            }
        }
        self.file_queue.select_existing_file(&video);
        true
    }
}

impl ScissorsRoot {
    /// Gives the clip's sound its own clip, or links the pair back together.
    pub(in crate::app) fn toggle_audio_link(&mut self, id: &str) -> bool {
        let edit = match audio_link(&self.project_timeline_clips(), id) {
            Some(AudioLink::Linked) => TimelineEdit::UnlinkAudio(id),
            Some(AudioLink::Unlinked { .. }) => TimelineEdit::LinkAudio(id),
            None => return false,
        };
        if !self.timeline_editor().apply(edit) {
            return false;
        }
        if let Some(id) = self.file_queue.selected_file_id().map(str::to_string) {
            self.select_project_clip(&id);
            // The pair was changed from its sound, so keep showing the sound.
            self.workspace_ui.tool = crate::app::inspector::AUDIO_TAB;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::project::tests::project;

    fn placed() -> (ScissorsRoot, String) {
        let mut root = project();
        assert!(root.add_library_clip("source"));
        let id = root.project.clips[0].id.clone();
        assert!(root.update_selected_config(|config| {
            config.selected_audio_tracks = vec![1];
            config.audio_volume = 40;
            true
        }));
        (root, id)
    }

    fn link(root: &ScissorsRoot, id: &str) -> Option<AudioLink> {
        audio_link(&root.project_timeline_clips(), id)
    }

    #[test]
    fn unlinking_moves_the_sound_and_its_settings_to_an_audio_track() {
        let (mut root, id) = placed();
        assert_eq!(link(&root, &id), Some(AudioLink::Linked));
        assert!(root.toggle_audio_link(&id));

        assert_eq!(root.project.clips.len(), 2);
        let sound = root.project.clips[1].clone();
        assert_eq!(sound.kind, SourceKind::Audio);
        assert_eq!(root.project.tracks.label(sound.track), "A1");
        assert_eq!(root.file_queue.selected_file_id(), Some(sound.id.as_str()));
        let volume = |root: &ScissorsRoot, id: &str| {
            root.file_queue.file_by_id(id).unwrap().config.audio_volume
        };
        assert_eq!((volume(&root, &id), volume(&root, &sound.id)), (100, 40));
        let sources = root.project_timeline_clips();
        assert!(sources[0].1.muted);
        assert!(!sources[1].1.muted);
        assert_eq!(sources[1].1.kind, "audio");

        // Linking from either half restores the clip.
        assert!(link(&root, &sound.id).unwrap().can_link());
        assert!(root.toggle_audio_link(&sound.id));
        assert_eq!(root.project.clips.len(), 1);
        assert_eq!(volume(&root, &id), 40);
        assert_eq!(link(&root, &id), Some(AudioLink::Linked));

        assert!(root.undo_timeline_edit());
        assert_eq!(root.project.clips.len(), 2);
        assert!(root.undo_timeline_edit());
        assert_eq!(root.project.clips.len(), 1);
        assert_eq!(volume(&root, &id), 40);
    }

    #[test]
    fn a_taken_audio_track_gets_a_new_one_that_goes_away_again() {
        let (mut root, id) = placed();
        assert!(root.toggle_audio_link(&id));
        assert!(root.add_library_clip_on_track("source", 0, 0));
        let tracks = root.project.tracks.len();
        // The second video clip starts after the first, so move it onto the first's stretch.
        assert!(root.add_project_track(TrackKind::Video));
        let second = root.project.clips[2].id.clone();
        assert!(root.move_project_clip_to_track(&second, tracks));
        assert!(root.move_project_clip(&second, 0));
        assert!(root.select_project_clip(&second));
        assert!(root.toggle_audio_link(&second));
        assert_eq!(root.project.tracks.count(TrackKind::Audio), 2);
        assert!(root.toggle_audio_link(&second));
        assert_eq!(root.project.tracks.count(TrackKind::Audio), 1);
    }

    #[test]
    fn moved_sound_cannot_be_linked_but_deleted_sound_can_be_restored() {
        let (mut root, id) = placed();
        assert!(root.toggle_audio_link(&id));
        let sound = root.project.clips[1].id.clone();
        assert!(root.move_project_clip(&sound, 1_500));
        assert!(!link(&root, &id).unwrap().can_link());
        assert!(!root.toggle_audio_link(&id));

        assert!(root.remove_project_clip(&sound));
        assert_eq!(
            link(&root, &id),
            Some(AudioLink::Unlinked {
                video: id.clone(),
                sound: None,
                aligned: false
            })
        );
        assert!(root.toggle_audio_link(&id));
        assert!(!root.project_timeline_clips()[0].1.muted);
    }
}
