// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Project document root, fonts, and missing-media queries.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Background, MediaItem, Timeline, Track, VideoSettings, wire};

/// A font the user added from disk.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFont {
    /// The family name titles refer to; removal leaves referring clips
    /// untouched so the face can come back when the file does.
    pub family: String,
    /// Where the font file lives on disk. Doubles as the duplicate check
    /// when adding.
    pub path: String,
}

/// The edit: everything the document stores except the app-level settings
/// (name, output format) that the host manages around it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// The bin: every imported file, shared by all timelines.
    #[serde(default, deserialize_with = "wire::list")]
    pub media: Vec<MediaItem>,
    /// Fonts the user added from disk, available to every title.
    #[serde(default, deserialize_with = "wire::list")]
    pub fonts: Vec<CustomFont>,
    /// Every timeline, in tab order. Always at least one. Behind `Arc` for
    /// the reason [`Timeline::clips`] is: a command on one timeline leaves
    /// the others shared with the undo snapshot.
    #[serde(default, deserialize_with = "wire::list")]
    pub timelines: Vec<Arc<Timeline>>,
    /// Which timeline commands act on. Maintained by the command layer, so
    /// it always names a member of `timelines`; [`Project::active`] degrades
    /// to the first timeline if it somehow does not.
    #[serde(default)]
    pub active_timeline_id: String,
    /// Top-level fields this build does not know, kept so they round-trip.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

/// A media reference that points to a non-existent file.
#[derive(Clone, Debug)]
pub struct MissingMedia {
    /// The media item's stable id (e.g. "m1", "m2").
    pub id: String,
    /// Display name in the bin.
    pub name: String,
    /// The absolute path that no longer exists on disk.
    pub path: String,
}

impl Project {
    /// A new project: one timeline, four lanes, at the default frame.
    pub fn new() -> Self {
        Self::with_video(VideoSettings::default())
    }

    /// A new project whose one timeline renders to `video` - what a project
    /// created from the launch screen's size and rate pickers starts as.
    pub fn with_video(video: VideoSettings) -> Self {
        Self {
            media: Vec::new(),
            fonts: Vec::new(),
            extra: Map::new(),
            timelines: vec![Arc::new(Timeline {
                id: "TL1".to_owned(),
                name: "Timeline 1".to_owned(),
                video,
                background: Background::None,
                tracks: (1..=4)
                    .map(|number| Track {
                        id: format!("T{number}"),
                        ..Track::default()
                    })
                    .collect(),
                clips: Vec::new(),
                linkage: true,
                extra: Map::new(),
            })],
            active_timeline_id: "TL1".to_owned(),
        }
    }

    /// The timeline being edited. The active id is maintained by the command
    /// layer, so a broken invariant here is a bug, not user input - but it
    /// degrades to the first timeline rather than panicking.
    pub fn active(&self) -> &Timeline {
        self.timelines
            .iter()
            .find(|timeline| timeline.id == self.active_timeline_id)
            .unwrap_or(&self.timelines[0])
    }

    /// Mutable twin of [`Project::active`], with the same degrade-to-first
    /// behaviour.
    pub fn active_mut(&mut self) -> &mut Timeline {
        let index = self
            .timelines
            .iter()
            .position(|timeline| timeline.id == self.active_timeline_id)
            .unwrap_or(0);
        Arc::make_mut(&mut self.timelines[index])
    }

    /// The bin entry with this id, or None if it was removed.
    pub fn media_by_id(&self, media_id: &str) -> Option<&MediaItem> {
        self.media.iter().find(|item| item.id == media_id)
    }

    /// Returns every media item whose file does not exist on disk.
    pub fn missing_media(&self) -> Vec<MissingMedia> {
        self.media
            .iter()
            .filter(|item| !std::path::Path::new(&item.path).exists())
            .map(|item| MissingMedia {
                id: item.id.clone(),
                name: item.name.clone(),
                path: item.path.clone(),
            })
            .collect()
    }
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

