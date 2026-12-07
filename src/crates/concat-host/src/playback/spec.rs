// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Playback input specifications and conversion from the export timeline.

use std::path::PathBuf;

use concat_core::animate::{Ease, Key, Track};
use serde::Deserialize;

/// One key of a clip's gain ride, as a spec carries it.
///
/// The engine's `animate::Key` in a shape serde can read: the same three
/// facts, with the timing function as its four control-point numbers.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GainKey {
    /// Where in the clip, `0..=1`.
    pub at: f64,
    /// Absolute linear gain there.
    pub gain: f64,
    /// The timing function into this key: a cubic bezier's two control
    /// points, `[x1, y1, x2, y2]`. Absent is a straight line.
    #[serde(default = "linear_ease")]
    pub ease: [f64; 4],
}

/// A straight line, for a spec that names no easing.
fn linear_ease() -> [f64; 4] {
    [0.0, 0.0, 1.0, 1.0]
}

/// One audible clip, as the window describes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipSpec {
    /// The media file.
    pub path: String,
    /// Which of the file's audio streams, by index; absent is the first.
    #[serde(default)]
    pub audio_stream: Option<u32>,
    /// Timeline seconds.
    pub start: f64,
    /// Timeline seconds the clip occupies.
    pub duration: f64,
    /// Seconds into the source file.
    pub source_start: f64,
    /// Linear gain. The whole clip's, unless `volume_curve` says otherwise.
    pub volume: f32,
    /// Gain as it changes over the clip, or empty for the constant above.
    /// A curve supersedes `volume` rather than multiplying it, matching the
    /// mixer - see `concat_media::audio::AudioClip`.
    #[serde(default)]
    pub volume_curve: Vec<GainKey>,
    /// Fade-in length in seconds.
    pub fade_in: f64,
    /// Fade-out length in seconds.
    pub fade_out: f64,
    /// Playback speed; 1.0 is the source's own.
    pub speed: f64,
    /// Whether a speed change keeps the pitch.
    pub preserve_pitch: bool,
    /// FFmpeg audio filter chain, or empty.
    #[serde(default)]
    pub chain: String,
    /// When set, this span is not a file but the mix of these clips under
    /// sound layers, over `start` to `start + duration` of the timeline,
    /// and it plays in their place there; see [`with_sound_layers`]. The
    /// fields above that describe a file are then unused.
    #[serde(default)]
    pub bus: Option<BusMix>,
}

/// The clips a stretch under sound layers mixes, and the layers.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BusMix {
    /// Every audible clip with something inside the stretch, whole: the
    /// mix cuts each at the stretch's edges on its own clock.
    pub clips: Vec<ClipSpec>,
    /// The sound layers over the stretch, in the order they are heard.
    pub layers: Vec<BusSpec>,
}

/// One sound layer, as a spec carries it; see `concat_media::audio::AudioBus`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BusSpec {
    /// Timeline seconds.
    pub start: f64,
    /// Timeline seconds it runs.
    pub duration: f64,
    /// The FFmpeg audio filters it runs over the mix.
    pub chain: String,
    /// How much of the treated sound replaces the untreated, `0..=1`.
    pub strength: f64,
    /// Ramp in, seconds.
    pub fade_in: f64,
    /// Ramp out, seconds.
    pub fade_out: f64,
}

impl BusSpec {
    pub(super) fn engine(&self) -> concat_media::audio::AudioBus {
        concat_media::audio::AudioBus {
            start: self.start,
            duration: self.duration,
            filter_chain: self.chain.clone(),
            strength: self.strength,
            fade_in: self.fade_in,
            fade_out: self.fade_out,
        }
    }
}

impl ClipSpec {
    /// The engine's view of this clip, for a mix.
    pub(super) fn engine(&self) -> concat_media::audio::AudioClip {
        concat_media::audio::AudioClip {
            path: PathBuf::from(&self.path),
            stream: self.audio_stream.map(|index| index as usize),
            start: self.start,
            duration: self.duration,
            source_start: self.source_start,
            speed: self.speed,
            preserve_pitch: self.preserve_pitch,
            volume: f64::from(self.volume),
            volume_curve: track_of(&self.volume_curve),
            fade_in: self.fade_in,
            fade_out: self.fade_out,
            filter_chain: self.chain.clone(),
        }
    }
}

/// What a flattened edit makes audible, as playback takes it: every clip
/// with sound through the exporter's own cut into pieces, so a curve or a
/// reverse sounds in the window as it will in the file, and the stretches
/// under sound layers mixed as the file mixes them. One definition for
/// every shell - the desktop window and the phone's alike.
pub fn audible(clips: &[concat_export::ExportClip]) -> Vec<ClipSpec> {
    let specs = clips
        .iter()
        .filter(|clip| {
            !clip.muted
                && (clip.kind == concat_export::ClipKind::Audio
                    || (clip.kind == concat_export::ClipKind::Video
                        && clip.has_audio.unwrap_or(true)))
        })
        .flat_map(concat_export::audio_pieces)
        .map(|piece| ClipSpec {
            path: piece.path.to_string_lossy().into_owned(),
            audio_stream: piece.stream.map(|index| index as u32),
            start: piece.start,
            duration: piece.duration,
            source_start: piece.source_start,
            volume: piece.volume as f32,
            volume_curve: piece
                .volume_curve
                .keys()
                .iter()
                .map(|key| GainKey {
                    at: key.at,
                    gain: key.value,
                    ease: [key.ease.x1, key.ease.y1, key.ease.x2, key.ease.y2],
                })
                .collect(),
            fade_in: piece.fade_in,
            fade_out: piece.fade_out,
            speed: piece.speed,
            preserve_pitch: piece.preserve_pitch,
            chain: piece.filter_chain,
            bus: None,
        })
        .collect();
    with_sound_layers(specs, &concat_export::audio_buses(clips))
}

/// `specs` with the stretches under sound layers mixed apart: one span per
/// run of layers that touch or overlap, carrying every clip with something
/// inside it and the layers over it. The clips themselves stay in the set,
/// whole - the player silences them under a span once that span is
/// decoded, and until then they are what is heard.
///
/// Layers are grouped so a span is the whole of what they cover together:
/// two that overlap are one sum treated twice, not two sums.
pub fn with_sound_layers(
    mut specs: Vec<ClipSpec>,
    layers: &[concat_media::audio::AudioBus],
) -> Vec<ClipSpec> {
    let layers: Vec<&concat_media::audio::AudioBus> =
        layers.iter().filter(|layer| layer.audible()).collect();
    if layers.is_empty() {
        return specs;
    }
    // In the order given, which is the order they are heard; grouped by
    // where they reach.
    let mut order: Vec<usize> = (0..layers.len()).collect();
    order.sort_by(|&a, &b| layers[a].start.total_cmp(&layers[b].start));
    let mut groups: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for index in order {
        let layer = layers[index];
        match groups.last_mut() {
            Some((_, end, members)) if layer.start <= *end => {
                *end = end.max(layer.end());
                members.push(index);
            }
            _ => groups.push((layer.start, layer.end(), vec![index])),
        }
    }
    let spans: Vec<ClipSpec> = groups
        .into_iter()
        .map(|(start, end, mut members)| {
            members.sort_unstable();
            let clips = specs
                .iter()
                .filter(|spec| spec.start < end && spec.start + spec.duration > start)
                .cloned()
                .collect();
            let over = members
                .into_iter()
                .map(|index| {
                    let layer = layers[index];
                    BusSpec {
                        start: layer.start,
                        duration: layer.duration,
                        chain: layer.filter_chain.clone(),
                        strength: layer.strength,
                        fade_in: layer.fade_in,
                        fade_out: layer.fade_out,
                    }
                })
                .collect();
            ClipSpec {
                path: String::new(),
                audio_stream: None,
                start,
                duration: end - start,
                source_start: 0.0,
                volume: 1.0,
                volume_curve: Vec::new(),
                fade_in: 0.0,
                fade_out: 0.0,
                speed: 1.0,
                preserve_pitch: true,
                chain: String::new(),
                bus: Some(BusMix {
                    clips,
                    layers: over,
                }),
            }
        })
        .collect();
    specs.extend(spans);
    specs
}

/// A spec's gain keys as the engine's track.
pub(super) fn track_of(keys: &[GainKey]) -> Track {
    Track::new(
        keys.iter()
            .map(|key| {
                let [x1, y1, x2, y2] = key.ease;
                Key {
                    at: key.at,
                    value: key.gain,
                    ease: Ease::new(x1, y1, x2, y2),
                }
            })
            .collect(),
    )
}

