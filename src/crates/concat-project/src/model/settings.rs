// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Timeline output settings and colour serialization.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{rgba_of, wire};

/// The colour a picture is in: SDR on Rec. 709, or HDR on Rec. 2020 with
/// the hybrid log-gamma or the perceptual quantiser transfer. A timeline's
/// is what it is output in; a media file's, what it was recorded in.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorSpace {
    /// Rec. 709, SDR: every timeline until its first HDR clip.
    #[default]
    Sdr,
    /// Rec. 2020 with HLG: what an iPhone records, and what a timeline
    /// becomes on its first HDR clip.
    Hlg,
    /// Rec. 2020 with PQ: HDR10.
    Pq,
}

impl ColorSpace {
    /// Standard dynamic range: what a document that says nothing is in.
    pub fn is_sdr(&self) -> bool {
        *self == ColorSpace::Sdr
    }

    /// High dynamic range, HLG or PQ.
    pub fn is_hdr(&self) -> bool {
        !self.is_sdr()
    }
}

/// A timeline's output frame, rate and colour.
///
/// The same four numbers the document's top-level `video` block has always
/// carried, now one set per timeline, and the colour it is output in. The
/// top-level block is still written, as the active timeline's frame and
/// rate, so a build that predates this reads the document it always did,
/// and a document from such a build gives every timeline that block on the
/// way in.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSettings {
    /// Output frame width in pixels.
    pub width: u32,
    /// Output frame height in pixels.
    pub height: u32,
    /// Numerator of the frame rate, e.g. 30000 for 29.97 fps.
    pub rate_num: i64,
    /// Denominator of the frame rate, e.g. 1001 for 29.97 fps.
    pub rate_den: i64,
    /// The colour the timeline is output in: SDR for every timeline from
    /// before HDR, and until its first HDR clip (see
    /// `Editor::follow_first_hdr`). Left out of the document for SDR, so
    /// those documents stay as they were.
    #[serde(default, skip_serializing_if = "ColorSpace::is_sdr")]
    #[serde(deserialize_with = "wire::color_space")]
    pub color_space: ColorSpace,
    /// What shows where no picture covers the frame - a gap, the space
    /// around a title, a clip fading in - as straight `[r, g, b, a]`,
    /// written `#rrggbb` in the document, or `#rrggbbaa` when it lets
    /// something show through: opaque black unless the project was given
    /// another (#456). Alpha zero is a transparent frame, for an overlay
    /// exported in a format that keeps alpha; a format that does not
    /// gets black there. Left out of the document while it is opaque
    /// black, so those documents stay as they were.
    #[serde(
        default = "opaque_black",
        skip_serializing_if = "is_black",
        with = "hex_rgba"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub canvas: [u8; 4],
}

/// The canvas every project had before it could be given one.
pub const OPAQUE_BLACK: [u8; 4] = [0, 0, 0, 255];

/// A canvas written as a bare array of channels, as the recents list and
/// the export and preview requests carry it: `[r, g, b, a]`, or `[r, g, b]`
/// as it was written before the canvas had an alpha, which is opaque. Any
/// other shape is opaque black, so one odd entry does not lose the rest of
/// what it is read with.
pub fn rgba_array<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<[u8; 4], D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let channels: Option<Vec<u8>> = value.as_array().and_then(|items| {
        items
            .iter()
            .map(|item| item.as_u64().and_then(|n| u8::try_from(n).ok()))
            .collect()
    });
    Ok(match channels.as_deref() {
        Some(&[r, g, b]) => [r, g, b, 255],
        Some(&[r, g, b, a]) => [r, g, b, a],
        _ => OPAQUE_BLACK,
    })
}

fn opaque_black() -> [u8; 4] {
    OPAQUE_BLACK
}

fn is_black(rgba: &[u8; 4]) -> bool {
    *rgba == OPAQUE_BLACK
}

/// A colour kept as four straight channels and written the way the
/// document writes every colour: `#rrggbb` while it is opaque,
/// `#rrggbbaa` when it is not. One that does not read is opaque black.
pub mod hex_rgba {
    use serde::{Deserialize, Deserializer, Serializer};

    /// `#rrggbb`, or `#rrggbbaa` short of opaque; lower case.
    pub fn serialize<S: Serializer>(rgba: &[u8; 4], serializer: S) -> Result<S::Ok, S::Error> {
        let [r, g, b, a] = *rgba;
        serializer.serialize_str(&if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        })
    }

    /// `#rrggbb` (opaque) or `#rrggbbaa`; opaque black for anything else.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 4], D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(value
            .as_str()
            .and_then(super::rgba_of)
            .unwrap_or(super::OPAQUE_BLACK))
    }
}

impl Default for VideoSettings {
    /// 1080p at 30 in SDR, the frame a fresh project has always been born
    /// with.
    fn default() -> Self {
        VideoSettings {
            width: 1920,
            height: 1080,
            rate_num: 30,
            rate_den: 1,
            color_space: ColorSpace::Sdr,
            canvas: OPAQUE_BLACK,
        }
    }
}

impl VideoSettings {
    /// The rate as a number, for anything that draws or counts frames.
    pub fn rate(self) -> f64 {
        self.rate_num as f64 / self.rate_den.max(1) as f64
    }

    /// This frame with every zero, negative or oversize field taken from
    /// `fallback` instead, and the rate as a pair when it is not one a video
    /// has (see [`FrameRate::checked`](concat_core::time::FrameRate::checked)):
    /// a document hand-edited into nonsense still opens at a size that is a
    /// size, and at a rate the frame arithmetic can count in.
    pub fn or(self, fallback: VideoSettings) -> VideoSettings {
        let settings = self.or_terms(fallback);
        if concat_core::time::FrameRate::checked(settings.rate_num, settings.rate_den).is_some() {
            settings
        } else {
            VideoSettings {
                rate_num: fallback.rate_num,
                rate_den: fallback.rate_den,
                ..settings
            }
        }
    }

    fn or_terms(self, fallback: VideoSettings) -> VideoSettings {
        VideoSettings {
            width: if Self::side_is_sane(self.width) {
                self.width
            } else {
                fallback.width
            },
            height: if Self::side_is_sane(self.height) {
                self.height
            } else {
                fallback.height
            },
            rate_num: if self.rate_num > 0 {
                self.rate_num
            } else {
                fallback.rate_num
            },
            rate_den: if self.rate_den > 0 {
                self.rate_den
            } else {
                fallback.rate_den
            },
            color_space: self.color_space,
            canvas: self.canvas,
        }
    }

    /// Whether every term is one a frame could actually have. A zero
    /// dimension or rate is never a real setting, only a caller bug, and
    /// writing one would poison the document until the next open. Neither
    /// is a rate whose terms overflow the frame arithmetic, nor a side past
    /// what a GPU can hold in one texture
    /// ([`MAX_SIDE`](concat_core::frame::MAX_SIDE)): a 10 000-pixel
    /// timeline panicked the export and the preview at the first texture.
    pub fn is_sane(self) -> bool {
        Self::side_is_sane(self.width)
            && Self::side_is_sane(self.height)
            && concat_core::time::FrameRate::checked(self.rate_num, self.rate_den).is_some()
    }

    fn side_is_sane(side: u32) -> bool {
        (1..=concat_core::frame::MAX_SIDE).contains(&side)
    }
}

