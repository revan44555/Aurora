// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Media-bin document types and their local invariants.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{ColorSpace, is_false, wire};

/// What a piece of media is. A still is not a video with one frame: it has no
/// intrinsic duration, so its length on a timeline is editorial.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    /// Moving pictures, with or without embedded sound.
    #[default]
    Video,
    /// Sound only; nothing to composite.
    Audio,
    /// A still, whose timeline length is editorial rather than intrinsic.
    Image,
}

/// What made a media file, when it was the editor and not the user's
/// import. The bin shelves such a file under Generated, by origin, and
/// keeps it out of the import shelves.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaOrigin {
    /// Read aloud by the speech sheet.
    Speech,
    /// A clip's sound rendered as it played - trimmed, at its speed, with
    /// its level, fades and effects baked in - as a file of its own.
    Processed,
}

/// One audio stream of a media file, as the probe reported it. A screen
/// recording keeps the desktop's sound and the microphone as two of these;
/// a clip names the one it plays by `index`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    /// The stream's index within the file - what [`super::Clip::audio_stream`] holds.
    pub index: u32,
    /// Codec short name, e.g. "aac". Informational.
    #[serde(default)]
    pub codec: String,
    /// Channel count: 1 mono, 2 stereo.
    #[serde(default)]
    pub channels: u32,
    /// Samples per second.
    #[serde(default)]
    pub sample_rate: u32,
    /// The name the file gives the track, when it gives one ("Desktop
    /// Audio", "Mic/Aux"); empty otherwise, and the UI numbers it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The track's language tag, e.g. "eng"; empty when unstated.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
}

/// The levels a media file's picture spans, when the person says so over
/// whatever the file claims: video range, 16-235, or full range, 0-255.
/// A screen recording written full and tagged nothing plays grey where it
/// should be black until it is read as `full`; a video-range file tagged
/// full crushes its shadows until it is read as `limited`. Set with
/// `Command::SetMediaColorRange`; absent means the file's own tag is read.
/// https://github.com/jub0t/Concat/issues/103
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorRange {
    /// 16-235: what broadcast, cameras and every player expect.
    Limited,
    /// 0-255: what screen recorders and some phones write.
    Full,
}

/// One entry in the media bin: a file the user imported, plus what the host's
/// probe learned about it. The probe metadata is stored, not re-derived, so a
/// document opens meaningfully even when the file itself is missing.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaItem {
    /// Minted by the editor ("m1", "m2", ...) and never re-issued, even
    /// across a save/load - clips reference media by this id.
    pub id: String,
    /// Absolute path on the user's disk. Doubles as the duplicate check:
    /// adding the same path twice is a no-op.
    pub path: String,
    /// Display name in the bin, normally the file's basename.
    pub name: String,
    /// Seconds. None when the container did not say.
    pub duration: Option<f64>,
    /// What the probe decided the file is; fixes which [`super::ClipKind`] its
    /// clips get.
    #[serde(deserialize_with = "wire::media_kind")]
    pub kind: MediaKind,
    /// Pixel width, when the file has pictures and the probe found one.
    pub width: Option<u32>,
    /// Pixel height, same terms as `width`.
    pub height: Option<u32>,
    /// Frames per second as a decimal - convenient for display, not exact.
    pub frame_rate: Option<f64>,
    /// The exact fraction the engine works in, e.g. "30000/1001".
    pub frame_rate_fraction: Option<String>,
    /// Codec name as the probe reported it, e.g. "h264". Informational.
    pub video_codec: Option<String>,
    /// Codec of the embedded audio, when there is any.
    pub audio_codec: Option<String>,
    /// Whether the file carries an audio stream; gates `DetachAudio`.
    pub has_audio: bool,
    /// Every audio stream the file carries, in file order, when the probe
    /// listed them. Empty for a file without sound and for a document from
    /// before the list was kept - `has_audio` still says whether there is
    /// sound at all. More than one is a recording with its tracks apart, and
    /// what lets a clip choose between them. Skipped when empty, so
    /// documents without such media stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "wire::list")]
    pub audio_tracks: Vec<AudioTrack>,
    /// True when this item is a template slot: a stand-in whose metadata says
    /// what kind of media belongs here, waiting to be replaced by the user's
    /// own file (`Command::FillSlot`). In a creator's own project the path is
    /// still real; only a packed template bundle blanks it. Skipped when
    /// false, so documents without templates stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub placeholder: bool,
    /// The levels the picture is read as, over the file's own tag; see
    /// [`ColorRange`]. Absent, and left out of the document, for the tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub color_range: Option<ColorRange>,
    /// What the probe found the picture recorded in: HLG or PQ for HDR.
    /// Left out of the document for SDR - and absent from one written
    /// before it was kept, which reads as SDR.
    #[serde(default, skip_serializing_if = "ColorSpace::is_sdr")]
    #[serde(deserialize_with = "wire::color_space")]
    pub color_space: ColorSpace,
    /// Where the file came from when the editor made it; see
    /// [`MediaOrigin`]. Absent, and left out of the document, for an
    /// import, and read as absent when it names an origin this build does
    /// not know - the file is still a file, just one shelved with the
    /// imports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub origin: Option<MediaOrigin>,
    /// Fields this build does not know, kept so a document written by a
    /// newer or a different build round-trips through this one intact.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl MediaItem {
    /// A nameless entry is called by its path.
    pub fn tidy(mut self) -> MediaItem {
        if self.name.is_empty() {
            self.name = self.path.clone();
        }
        self
    }

    /// Which row of `audio_tracks` a clip's `audio_stream` is: the named
    /// stream's position, or the first row for a clip that names none or
    /// names a stream this file does not have - the same fallback the
    /// engine's readers make.
    pub fn audio_track_position(&self, stream: Option<u32>) -> usize {
        stream
            .and_then(|index| {
                self.audio_tracks
                    .iter()
                    .position(|track| track.index == index)
            })
            .unwrap_or(0)
    }
}

