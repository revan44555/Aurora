// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Timeline document model and read-only timeline queries.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Background, Clip, Track, VideoSettings, is_true, wire, yes};

/// One timeline: a name and its lanes and clips. Every operation takes the
/// project and works on whichever timeline is active.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Timeline {
    /// Minted by the editor ("tl2", ...), except the founding "TL1".
    pub id: String,
    /// The tab label; "Timeline N" by default, renameable but never blank.
    pub name: String,
    /// The frame this timeline renders to and the rate it runs at. Each
    /// timeline's own: a vertical cut for one platform and a wide one for
    /// another are different frames of the same media, and that is most of
    /// what a second timeline is for.
    #[serde(default)]
    pub video: VideoSettings,
    /// What fills the frame behind the pictures on the lowest picture lane,
    /// where they do not reach it; see [`Timeline::background_of`]. The
    /// timeline's rather than [`VideoSettings`]' because that is the four
    /// numbers a frame is, copied and compared everywhere, and this names
    /// media. Black, and left out of the document, until one is chosen.
    #[serde(default, skip_serializing_if = "Background::is_none")]
    #[serde(deserialize_with = "wire::background")]
    pub background: Background,
    /// The lanes, top to bottom. Never empty - `RemoveTrack` keeps a floor
    /// of one.
    #[serde(deserialize_with = "wire::list")]
    pub tracks: Vec<Track>,
    /// Every clip on this timeline, in insertion order, not time order -
    /// readers must sort by `start` where order matters.
    ///
    /// Behind `Arc` so that cloning the timeline - which undo does before
    /// every command - copies one pointer per clip, and only the clip a
    /// command then writes to is copied for real ([`Arc::make_mut`] in
    /// [`Timeline::clip_mut`]). Reading through the `Arc` is transparent.
    #[serde(deserialize_with = "wire::list")]
    pub clips: Vec<Arc<Clip>>,
    /// Linkage: whether the other lanes follow an edit that closes up or
    /// opens the main lane ([`Timeline::background_lane`]), so a caption,
    /// a title, an overlay or a sound placed against the footage stays on
    /// the frames it was placed against. CapCut's Linkage, Final Cut's
    /// connected clips. On unless turned off, and left out of the document
    /// while on.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub linkage: bool,
    /// Fields this build does not know, kept so they round-trip.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline {
            id: String::new(),
            name: "Timeline".to_owned(),
            video: VideoSettings::default(),
            background: Background::None,
            tracks: Vec::new(),
            clips: Vec::new(),
            linkage: true,
            extra: Map::new(),
        }
    }
}

impl Timeline {
    /// The clip with this id, or None if it is not on this timeline - which
    /// most commands treat as a tolerated no-op, not an error.
    pub fn clip(&self, clip_id: &str) -> Option<&Clip> {
        self.clips
            .iter()
            .find(|clip| clip.id == clip_id)
            .map(Arc::as_ref)
    }

    /// Mutable twin of [`Timeline::clip`]. The clip is copied out of any
    /// undo snapshot still sharing it before the reference is handed back.
    pub fn clip_mut(&mut self, clip_id: &str) -> Option<&mut Clip> {
        self.clips
            .iter_mut()
            .find(|clip| clip.id == clip_id)
            .map(Arc::make_mut)
    }

    /// Mutable access to the clip at `index`, copied out of any snapshot
    /// sharing it first. The `Vec` index twin of [`Timeline::clip_mut`].
    pub fn clip_at_mut(&mut self, index: usize) -> &mut Clip {
        Arc::make_mut(&mut self.clips[index])
    }

    /// The clips `keep` picks, mutable, each copied out of any snapshot
    /// sharing it only once picked: a ripple that moves ten clips of five
    /// thousand copies ten, and the undo step stays the size of the edit
    /// (audit 2026-09-23, #8).
    pub fn clips_where(
        &mut self,
        mut keep: impl FnMut(&Clip) -> bool,
    ) -> impl Iterator<Item = &mut Clip> {
        self.clips
            .iter_mut()
            .filter(move |clip| keep(clip))
            .map(Arc::make_mut)
    }

    /// The track with this id, or None if it was removed.
    pub fn track(&self, track_id: &str) -> Option<&Track> {
        self.tracks.iter().find(|track| track.id == track_id)
    }

    /// The lane whose pictures have a background: the lowest lane holding a
    /// video or a still - the main picture of the cut, where CapCut has its
    /// main track. Lowest rather than simply the first lane, so a cut whose
    /// bottom lane holds only music still has one. None for a timeline
    /// without a picture.
    pub fn background_lane(&self) -> Option<&str> {
        self.tracks
            .iter()
            .find(|track| {
                self.clips
                    .iter()
                    .any(|clip| clip.track_id == track.id && clip.kind.is_visual())
            })
            .map(|track| track.id.as_str())
    }

    /// What fills the frame behind `clip`: its own background, else the
    /// timeline's, for a video or a still on [`Timeline::background_lane`];
    /// None for any other clip, and for one whose background is black.
    /// Titles, shapes and pictures on the lanes above sit over the frame the
    /// main picture and its background have already filled, so they never
    /// have one of their own.
    pub fn background_of<'a>(&'a self, clip: &'a Clip) -> Option<&'a Background> {
        self.background_on(clip, self.background_lane())
    }

    /// [`Timeline::background_of`] with the lane found once, by
    /// [`Timeline::background_lane`], for a caller asking of every clip.
    pub fn background_on<'a>(
        &'a self,
        clip: &'a Clip,
        lane: Option<&str>,
    ) -> Option<&'a Background> {
        if !clip.kind.is_visual() || lane != Some(clip.track_id.as_str()) {
            return None;
        }
        let background = clip.background.as_ref().unwrap_or(&self.background);
        (!background.is_none()).then_some(background)
    }

    /// Where the last clip ends. Zero for an empty timeline.
    pub fn duration(&self) -> f64 {
        self.clips
            .iter()
            .map(|clip| clip.start + clip.duration)
            .fold(0.0, f64::max)
    }
}

