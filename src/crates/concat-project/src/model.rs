// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The document model: what a Concat project *is*.
//!
//! Times are `f64` seconds here because that is what the on-disk format
//! stores, and the documents that exist freeze the format. The conversion
//! to exact rationals stays at the render boundary - `concat-export`'s
//! timeline builder. Moving the *document* to rational time is a format
//! decision for a deliberate version 2, made once, here.
//!
//! Serde names are camelCase: that is the document's spelling.

mod clip;
mod media;
mod project;
mod settings;
mod timeline;

pub use clip::{Clip, ClipKind};
pub use media::{AudioTrack, ColorRange, MediaItem, MediaKind, MediaOrigin};
pub use project::{CustomFont, MissingMedia, Project};
pub use settings::{ColorSpace, OPAQUE_BLACK, VideoSettings, hex_rgba, rgba_array};
pub use timeline::Timeline;

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

fn unity() -> f64 {
    1.0
}

fn is_unity(value: &f64) -> bool {
    *value == 1.0
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_true(value: &bool) -> bool {
    *value
}

/// A lane. Deliberately untyped: any media goes on any track.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Track {
    /// Minted per timeline ("t5", or "T1".."T4" for the first timeline's
    /// starter lanes); never shared between timelines.
    pub id: String,
    /// Video clips on this track are left out of the composite when false.
    pub visible: bool,
    /// Audio on this track is silent when true.
    pub muted: bool,
    /// Fields this build does not know, kept so they round-trip.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl Default for Track {
    fn default() -> Self {
        Track {
            id: String::new(),
            visible: true,
            muted: false,
            extra: Map::new(),
        }
    }
}

/// One applied audio filter or video effect: a catalogue id plus whatever
/// parameters were set. The catalogues themselves (and the FFmpeg strings
/// they build) live in the UI today; the model only stores the numbers.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedFilter {
    /// Which catalogue entry this is, e.g. "sepia". Not minted; an id the
    /// catalogue no longer knows is simply skipped at render time.
    pub id: String,
    /// The user's knob settings, keyed by parameter name. Missing keys mean
    /// the catalogue's defaults; ordered so serialisation is stable.
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// False bypasses without losing settings. Absent means enabled.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The knobs that ride rather than hold: a sorted run of keys per
    /// parameter name, each `at` a fraction of the clip like a `ClipKey`'s.
    /// A parameter with keys is played from them and its `params` entry is
    /// only what it falls back to with the keys taken off.
    #[serde(
        default,
        deserialize_with = "wire::runs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub keys: BTreeMap<String, Vec<ParamKey>>,
}

fn yes() -> bool {
    true
}

/// One key on one parameter of an applied effect; see `AppliedFilter::keys`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamKey {
    /// Where in the clip, as a fraction of its timeline length, `0..=1`.
    pub at: f64,
    /// The value there, in the parameter's own units.
    pub value: f64,
    /// How this key is approached from the previous one.
    #[serde(default)]
    pub ease: KeyEase,
}

impl AppliedFilter {
    /// A link with nothing set: the package's defaults, enabled.
    pub fn new(id: impl Into<String>) -> AppliedFilter {
        AppliedFilter {
            id: id.into(),
            params: BTreeMap::new(),
            enabled: true,
            keys: BTreeMap::new(),
        }
    }

    /// This parameter's keys, in order; empty for one that holds still.
    pub fn keys_on(&self, key: &str) -> &[ParamKey] {
        self.keys.get(key).map_or(&[], Vec::as_slice)
    }

    /// Whether this parameter rides at all.
    pub fn is_keyed(&self, key: &str) -> bool {
        !self.keys_on(key).is_empty()
    }

    /// The index into this parameter's keys of the one at `at`, within
    /// `KEY_EPSILON`, choosing the nearest when two are in reach.
    pub fn key_at(&self, key: &str, at: f64) -> Option<usize> {
        self.keys_on(key)
            .iter()
            .enumerate()
            .filter(|(_, held)| (held.at - at).abs() <= KEY_EPSILON)
            .min_by(|(_, a), (_, b)| (a.at - at).abs().total_cmp(&(b.at - at).abs()))
            .map(|(index, _)| index)
    }

    /// This parameter's keys as the engine plays them.
    pub fn track_on(&self, key: &str) -> concat_core::animate::Track {
        concat_core::animate::Track::new(
            self.keys_on(key)
                .iter()
                .map(|held| concat_core::animate::Key {
                    at: held.at,
                    value: held.value,
                    ease: held.ease.into(),
                })
                .collect(),
        )
    }

    /// What a parameter is worth at `at`: its ride where it is keyed, and
    /// otherwise what `params` holds, or `fallback` - the package's default,
    /// which the model does not know - when that holds nothing either.
    pub fn value_at(&self, key: &str, at: f64, fallback: f64) -> f64 {
        let constant = self.params.get(key).copied().unwrap_or(fallback);
        if !self.is_keyed(key) {
            return constant;
        }
        self.track_on(key).value_at(at, constant)
    }

    /// Every set parameter at `at`: `params` with each keyed one replaced
    /// by its ride's value there. What a renderer resolves a frame from.
    pub fn params_at(&self, at: f64) -> BTreeMap<String, f64> {
        let mut set = self.params.clone();
        for (key, held) in &self.keys {
            if held.is_empty() {
                continue;
            }
            let rest = self.params.get(key).copied().unwrap_or(0.0);
            set.insert(key.clone(), self.track_on(key).value_at(at, rest));
        }
        set
    }

    /// The nearest key strictly before `at`, and the nearest strictly after;
    /// see `Clip::keys_around`.
    pub fn keys_around(&self, key: &str, at: f64) -> (Option<f64>, Option<f64>) {
        let mut before: Option<f64> = None;
        let mut after: Option<f64> = None;
        for held in self.keys_on(key) {
            if held.at < at - KEY_EPSILON {
                before = Some(before.map_or(held.at, |seen: f64| seen.max(held.at)));
            } else if held.at > at + KEY_EPSILON {
                after = Some(after.map_or(held.at, |seen: f64| seen.min(held.at)));
            }
        }
        (before, after)
    }

    /// Sets a key, replacing whichever key on that parameter was already
    /// within `KEY_EPSILON` of `at`. Keeps the run sorted by `at`.
    pub fn set_key(&mut self, key: &str, at: f64, value: f64, ease: KeyEase) {
        if !at.is_finite() || !value.is_finite() {
            return;
        }
        let at = at.clamp(0.0, 1.0);
        let slot = self.key_at(key, at);
        let run = self.keys.entry(key.to_owned()).or_default();
        match slot {
            Some(index) => run[index] = ParamKey { at, value, ease },
            None => run.push(ParamKey { at, value, ease }),
        }
        run.sort_by(|a, b| a.at.total_cmp(&b.at));
    }

    /// Removes this parameter's key at `at`, if there is one. True when a
    /// key actually went; the run goes with its last key.
    pub fn clear_key(&mut self, key: &str, at: f64) -> bool {
        let Some(index) = self.key_at(key, at) else {
            return false;
        };
        if let Some(run) = self.keys.get_mut(key) {
            run.remove(index);
            if run.is_empty() {
                self.keys.remove(key);
            }
        }
        true
    }

    /// Takes every key off one parameter. True when there were any.
    pub fn clear_keys(&mut self, key: &str) -> bool {
        self.keys.remove(key).is_some_and(|run| !run.is_empty())
    }

    /// Drops keys that are not finite or not in `0..=1`, empty runs with
    /// them, and orders what is left. For the document reader.
    pub fn sort_keys(&mut self) {
        for run in self.keys.values_mut() {
            run.retain(|key| {
                key.at.is_finite() && key.value.is_finite() && (0.0..=1.0).contains(&key.at)
            });
            run.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
        self.keys.retain(|_, run| !run.is_empty());
    }
}

/// How a picture's background is taken away when there is no key colour
/// to remove: a person mask found by the cutout model, alone or corrected
/// by hand.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cutout {
    /// Automatic keeps what the model finds; custom adds the strokes.
    pub mode: CutoutMode,
    /// What the model looks for.
    #[serde(default, skip_serializing_if = "Subject::is_auto")]
    pub subject: Subject,
    /// How far the edge is softened, as a fraction of the picture's width.
    #[serde(default = "default_feather")]
    pub feather: f64,
    /// Corrections painted on the monitor, in the order they were made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Stroke>,
}

/// The two ways a cutout decides what stays.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutoutMode {
    /// The model's mask as it is.
    Auto,
    /// The model's mask, then the strokes over it.
    Custom,
}

/// What a cutout keeps: the person the matting model finds, the one
/// thing the picture is of whatever it is, or whichever of those the
/// analysis decides fits the footage.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Subject {
    /// A person when the person model finds one, the object otherwise.
    #[default]
    Auto,
    /// The person model, always.
    Person,
    /// The object model, always.
    Object,
}

impl Subject {
    /// The default, left out of the document.
    pub fn is_auto(&self) -> bool {
        *self == Subject::Auto
    }

    /// The name the mask cache is keyed by.
    pub fn key(&self) -> &'static str {
        match self {
            Subject::Auto => "auto",
            Subject::Person => "person",
            Subject::Object => "object",
        }
    }
}

/// One brush stroke over a cutout: which tool, how wide, and where it went.
/// Points are fractions of the source picture, `(0, 0)` its top-left, so a
/// stroke survives a change of output size, a crop or a flip.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
    /// What the stroke does to the mask beneath it.
    pub tool: BrushTool,
    /// The brush's diameter as a fraction of the picture's width.
    pub size: f64,
    /// The path, as `[x, y]` fractions.
    pub points: Vec<[f64; 2]>,
    /// The source instant, in seconds, the stroke was painted at: the
    /// frame a smart brush reads the thing under it from. Absent on
    /// strokes from before it was recorded, which paint as plain discs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
}

/// The four brushes of a custom cutout.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrushTool {
    /// Keeps what the model thought might be the subject under the stroke.
    SmartBrush,
    /// Keeps everything under the stroke.
    Brush,
    /// Removes what the model was unsure of under the stroke.
    SmartEraser,
    /// Removes everything under the stroke.
    Eraser,
}

/// The edge softness a cutout starts with.
pub const DEFAULT_FEATHER: f64 = 0.01;
/// The widest an edge may be softened.
pub const MAX_FEATHER: f64 = 0.1;
/// The brush's narrowest and widest, as fractions of the picture's width.
pub const MIN_BRUSH: f64 = 0.005;
/// See [`MIN_BRUSH`].
pub const MAX_BRUSH: f64 = 0.5;

fn default_feather() -> f64 {
    DEFAULT_FEATHER
}

impl Cutout {
    /// An automatic cutout with the default edge.
    pub fn auto() -> Cutout {
        Cutout {
            mode: CutoutMode::Auto,
            subject: Subject::Auto,
            feather: DEFAULT_FEATHER,
            strokes: Vec::new(),
        }
    }

    /// The feather held to its range, every stroke to its own, and strokes
    /// with nowhere to go dropped.
    pub fn tidy(mut self) -> Cutout {
        self.feather = if self.feather.is_finite() {
            self.feather.clamp(0.0, MAX_FEATHER)
        } else {
            DEFAULT_FEATHER
        };
        self.strokes = self.strokes.into_iter().filter_map(Stroke::tidy).collect();
        self
    }
}

impl Stroke {
    /// Whether the stroke's tool reads the picture rather than painting
    /// a disc: the smart brush and the smart eraser.
    pub fn is_smart(&self) -> bool {
        matches!(self.tool, BrushTool::SmartBrush | BrushTool::SmartEraser)
    }

    /// The size held to its range and the points to the picture; `None`
    /// for a stroke with no points left.
    pub fn tidy(mut self) -> Option<Stroke> {
        self.size = if self.size.is_finite() {
            self.size.clamp(MIN_BRUSH, MAX_BRUSH)
        } else {
            MIN_BRUSH
        };
        self.at = self.at.filter(|at| at.is_finite()).map(|at| at.max(0.0));
        self.points.retain(|[x, y]| x.is_finite() && y.is_finite());
        for point in &mut self.points {
            point[0] = point[0].clamp(-0.5, 1.5);
            point[1] = point[1].clamp(-0.5, 1.5);
        }
        (!self.points.is_empty()).then_some(self)
    }
}

/// A clip's stabilization: the camera's shake taken out of the picture.
///
/// The camera's movement is measured once, frame to frame, by the host's
/// analysis and cached in the project folder beside the masks; these are
/// the settings the smooth path and the correction are worked out from,
/// live, whenever they change. Off is no `Stabilize` at all.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stabilize {
    /// How much of the camera's movement is smoothed away, `0..=1`: low
    /// keeps a pan or a glide and takes out the jitter, high leaves only
    /// the slowest of moves. Measured on the timeline, so a clip sped up
    /// is smoothed as calmly as one at its own pace.
    pub smoothness: f64,
    /// The most the picture may be zoomed to hide the edges the correction
    /// moves into view, `1..=MAX_STABILIZE_ZOOM`. The zoom used is the
    /// least the whole clip needs, up to this; past it the correction is
    /// eased where it would show an edge.
    pub max_zoom: f64,
    /// Lock the frame entirely, as on a tripod, rather than follow the
    /// camera's intended move.
    #[serde(skip_serializing_if = "is_false")]
    pub tripod: bool,
    /// Leave the camera's roll as shot: only its drift and its zoom are
    /// corrected.
    #[serde(skip_serializing_if = "is_false")]
    pub keep_rotation: bool,
}

/// The smoothness a stabilization starts with.
pub const DEFAULT_STABILIZE_SMOOTHNESS: f64 = 0.5;
/// The zoom a stabilization may use to begin with: a fifth larger.
pub const DEFAULT_STABILIZE_ZOOM: f64 = 1.2;
/// The most a stabilization may zoom: half again.
pub const MAX_STABILIZE_ZOOM: f64 = 1.5;

impl Default for Stabilize {
    fn default() -> Self {
        Stabilize {
            smoothness: DEFAULT_STABILIZE_SMOOTHNESS,
            max_zoom: DEFAULT_STABILIZE_ZOOM,
            tripod: false,
            keep_rotation: false,
        }
    }
}

impl Stabilize {
    /// Every number held to its range, a number that is not one to its
    /// default.
    pub fn tidy(self) -> Stabilize {
        Stabilize {
            smoothness: if self.smoothness.is_finite() {
                self.smoothness.clamp(0.0, 1.0)
            } else {
                DEFAULT_STABILIZE_SMOOTHNESS
            },
            max_zoom: if self.max_zoom.is_finite() {
                self.max_zoom.clamp(1.0, MAX_STABILIZE_ZOOM)
            } else {
                DEFAULT_STABILIZE_ZOOM
            },
            ..self
        }
    }
}

/// A crop: what is taken off each edge, as fractions of the source.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crop {
    /// Off the left, `0..1`.
    pub left: f64,
    /// Off the top.
    pub top: f64,
    /// Off the right.
    pub right: f64,
    /// Off the bottom.
    pub bottom: f64,
}

impl Crop {
    /// True when nothing is cut.
    pub fn is_none(&self) -> bool {
        self.left <= 0.0 && self.top <= 0.0 && self.right <= 0.0 && self.bottom <= 0.0
    }

    /// Each edge held to `0..=0.9`, and a pair that would meet pulled back
    /// so at least a tenth of the picture is left.
    pub fn tidy(self) -> Crop {
        let mut out = Crop {
            left: self.left.clamp(0.0, 0.9),
            top: self.top.clamp(0.0, 0.9),
            right: self.right.clamp(0.0, 0.9),
            bottom: self.bottom.clamp(0.0, 0.9),
        };
        if out.left + out.right > 0.9 {
            out.right = (0.9 - out.left).max(0.0);
        }
        if out.top + out.bottom > 0.9 {
            out.bottom = (0.9 - out.top).max(0.0);
        }
        out
    }
}

/// What fills the frame where the picture does not reach: the bars either
/// side of a wide shot in a tall frame, or the margin round a picture
/// scaled down. Nothing - black, as every project was before there was a
/// choice - a blurred, enlarged copy of the clip's own frame, a colour, or
/// a still from the bin.
///
/// A timeline carries one ([`Timeline::background`]) and a clip may carry
/// its own over it ([`Clip::background`]); which clips have one at all is
/// [`Timeline::background_of`]'s to say.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Background {
    /// Black: nothing drawn behind the picture.
    #[default]
    None,
    /// The clip's own frame, enlarged to cover the whole frame and blurred.
    Blur {
        /// How soft, `0..=1`: a blur of a twelfth of the frame's shorter
        /// side at one.
        amount: f64,
    },
    /// One flat colour, `#rrggbb`.
    Color {
        /// The colour, as a title's colours are written.
        color: String,
    },
    /// A still from the bin, enlarged to cover the frame.
    Image {
        /// The bin item. One that has gone, or none yet, draws nothing.
        media_id: String,
    },
}

impl Background {
    /// How soft a blur starts: soft enough that the copy behind reads as
    /// colour and light rather than as a second picture.
    pub const DEFAULT_BLUR: f64 = 0.5;

    /// True for black, the background that draws nothing.
    pub fn is_none(&self) -> bool {
        *self == Background::None
    }

    /// The amount held to `0..=1` and a colour that is not `#rrggbb` turned
    /// to black: what the document reader and every command make of a value
    /// before it is kept. A still naming no media stays one - the kind is
    /// chosen and the still not yet - and draws nothing.
    pub fn tidy(self) -> Background {
        match self {
            Background::Blur { amount } => Background::Blur {
                amount: if amount.is_finite() {
                    amount.clamp(0.0, 1.0)
                } else {
                    Background::DEFAULT_BLUR
                },
            },
            Background::Color { color } => Background::Color {
                color: match rgb_of(&color) {
                    Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
                    None => "#000000".to_owned(),
                },
            },
            other => other,
        }
    }

    /// The colour's channels, for a colour background whose colour reads.
    pub fn rgb(&self) -> Option<[u8; 3]> {
        match self {
            Background::Color { color } => rgb_of(color),
            _ => None,
        }
    }
}

/// `#rrggbb` (or `#rrggbbaa`, its alpha ignored) as three channels.
/// `#rrggbb` (opaque) or `#rrggbbaa` as four straight channels.
fn rgba_of(hex: &str) -> Option<[u8; 4]> {
    let [r, g, b] = rgb_of(hex)?;
    let digits = hex.trim().strip_prefix('#')?;
    let a = match digits.len() {
        8 => u8::from_str_radix(&digits[6..8], 16).ok()?,
        _ => 255,
    };
    Some([r, g, b, a])
}

fn rgb_of(hex: &str) -> Option<[u8; 3]> {
    let digits = hex.trim().strip_prefix('#')?;
    if !(digits.len() == 6 || digits.len() == 8) || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// The two ways a picture can be sized to the frame in one go.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Framing {
    /// The whole picture in the frame, as large as it goes: bars where the
    /// shapes differ. Every picture's size before it is touched.
    Fit,
    /// The frame covered, the picture centred and cut at the edges that
    /// overhang it.
    Fill,
}

/// The scale over the fitted size at which a `picture` (its pixels, after
/// the crop) turned by `rotation` degrees fits in or covers `frame`,
/// centred. Scale one is contain-fitted unturned, which is what a picture
/// is drawn at before it is scaled ([`Clip::scale`]); a turn asks more of a
/// fill and less of a fit, since a turned rectangle's corners reach
/// further.
pub fn framing_scale(
    framing: Framing,
    picture: (f64, f64),
    frame: (f64, f64),
    rotation: f64,
) -> Option<f64> {
    let (cw, ch) = picture;
    let (width, height) = frame;
    if !(cw > 0.0 && ch > 0.0 && width > 0.0 && height > 0.0 && rotation.is_finite()) {
        return None;
    }
    let fit = (width / cw).min(height / ch);
    let (fw, fh) = (cw * fit, ch * fit);
    let turn = rotation.to_radians();
    let (cos, sin) = (turn.cos().abs(), turn.sin().abs());
    let scale = match framing {
        // The turned picture's bounding box inside the frame.
        Framing::Fit => (width / (fw * cos + fh * sin)).min(height / (fw * sin + fh * cos)),
        // The frame, turned into the picture's own axes, inside the picture.
        Framing::Fill => ((width * cos + height * sin) / fw).max((width * sin + height * cos) / fh),
    };
    // Rounded to a millionth, so a fit of an unturned picture is exactly
    // the one it has always been drawn at, not a hair under.
    let scale = (scale * 1e6).round() / 1e6;
    Some(scale.clamp(ranges::MIN_SCALE, ranges::MAX_SCALE))
}

/// Which shape a clip's mask keeps. The names are written into project
/// files, so they are stable for ever.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaskShape {
    /// The part of the picture on one side of a line through the centre.
    Linear,
    /// A band along a line through the centre: the line mirrored.
    Mirror,
    /// An ellipse; a circle when its box is square. The default, and what
    /// the reader falls back to.
    #[default]
    Circle,
    /// A box, its corners rounded by the mask's `roundness`.
    Rectangle,
    /// A heart, point down.
    Heart,
    /// A five-pointed star, point up.
    Star,
}

impl MaskShape {
    /// Every shape, in the order the pickers list them.
    pub const ALL: [MaskShape; 6] = [
        MaskShape::Linear,
        MaskShape::Mirror,
        MaskShape::Circle,
        MaskShape::Rectangle,
        MaskShape::Heart,
        MaskShape::Star,
    ];

    /// The engine's shape.
    pub fn engine(self) -> concat_core::mask::MaskShape {
        use concat_core::mask::MaskShape as Engine;
        match self {
            MaskShape::Linear => Engine::Linear,
            MaskShape::Mirror => Engine::Mirror,
            MaskShape::Circle => Engine::Circle,
            MaskShape::Rectangle => Engine::Rectangle,
            MaskShape::Heart => Engine::Heart,
            MaskShape::Star => Engine::Star,
        }
    }
}

/// A shape that keeps part of a clip's picture: CapCut's Mask. Drawn over
/// the picture as it is seen - after the crop and the flips, before the
/// placement - so it moves, scales and turns with the clip, and multiplies
/// with the cutout's matte and everything else that weighs the picture.
///
/// Its numbers other than the shape and the invert can be keyed, as the
/// placement's can (`KeyProperty::MaskX` and on); a keyed number's keys
/// replace the constant here.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipMask {
    /// What it keeps.
    #[serde(deserialize_with = "wire::mask_shape")]
    pub shape: MaskShape,
    /// The centre's offset from the picture's centre, as a fraction of the
    /// picture's width; positive is right.
    pub x: f64,
    /// The same down the picture's height; positive is down.
    pub y: f64,
    /// The box's width, as a fraction of the picture's shorter side - the
    /// unit that keeps a circle round on any aspect.
    pub width: f64,
    /// The box's height, on the same terms; a mirror's thickness.
    pub height: f64,
    /// Clockwise degrees about the mask's centre.
    pub rotation: f64,
    /// How round a rectangle's corners are, `0..=1`.
    pub roundness: f64,
    /// How soft the edge is, `0..=1`: one fades across half the picture's
    /// shorter side.
    pub feather: f64,
    /// Keeps the outside of the shape instead of the inside.
    #[serde(skip_serializing_if = "is_false")]
    pub invert: bool,
}

impl Default for ClipMask {
    fn default() -> Self {
        ClipMask::of(MaskShape::Circle)
    }
}

impl ClipMask {
    /// The smallest a mask's box may be, each way.
    pub const MIN_SIZE: f64 = 0.01;
    /// The largest, each way: four times the shorter side covers the
    /// longest side of any picture a person would mask.
    pub const MAX_SIZE: f64 = 4.0;
    /// How far off the picture's centre a mask may be moved, in its sides.
    pub const MAX_OFFSET: f64 = 2.0;

    /// A mask of `shape` at the size and place a new one starts from: in
    /// the middle, two thirds of the shorter side across - a band a third
    /// thick, a rectangle a little wider than tall.
    pub fn of(shape: MaskShape) -> ClipMask {
        let (width, height) = match shape {
            MaskShape::Linear => (1.0, 1.0),
            MaskShape::Mirror => (1.0, 0.33),
            MaskShape::Rectangle => (0.8, 0.5),
            MaskShape::Circle | MaskShape::Heart | MaskShape::Star => (0.66, 0.66),
        };
        ClipMask {
            shape,
            x: 0.0,
            y: 0.0,
            width,
            height,
            rotation: 0.0,
            roundness: 0.0,
            feather: 0.0,
            invert: false,
        }
    }

    /// A number held to the range its field may hold; see [`Self::tidy`].
    /// What a key on that number is held to as well.
    pub fn clamp(property: KeyProperty, value: f64) -> f64 {
        match property {
            KeyProperty::MaskX | KeyProperty::MaskY => {
                value.clamp(-Self::MAX_OFFSET, Self::MAX_OFFSET)
            }
            KeyProperty::MaskWidth | KeyProperty::MaskHeight => {
                value.clamp(Self::MIN_SIZE, Self::MAX_SIZE)
            }
            KeyProperty::MaskRoundness | KeyProperty::MaskFeather => value.clamp(0.0, 1.0),
            // A turn is a turn however many times round; a key past one is
            // a spin, so neither is wrapped.
            _ => value,
        }
    }

    /// The number a keyable property names, or None for a property that
    /// is not the mask's.
    pub fn get(&self, property: KeyProperty) -> Option<f64> {
        Some(match property {
            KeyProperty::MaskX => self.x,
            KeyProperty::MaskY => self.y,
            KeyProperty::MaskWidth => self.width,
            KeyProperty::MaskHeight => self.height,
            KeyProperty::MaskRotation => self.rotation,
            KeyProperty::MaskRoundness => self.roundness,
            KeyProperty::MaskFeather => self.feather,
            _ => return None,
        })
    }

    /// Sets the number a keyable property names, held to its range. A
    /// property that is not the mask's changes nothing.
    pub fn set(&mut self, property: KeyProperty, value: f64) {
        if !value.is_finite() {
            return;
        }
        let value = Self::clamp(property, value);
        match property {
            KeyProperty::MaskX => self.x = value,
            KeyProperty::MaskY => self.y = value,
            KeyProperty::MaskWidth => self.width = value,
            KeyProperty::MaskHeight => self.height = value,
            KeyProperty::MaskRotation => self.rotation = value,
            KeyProperty::MaskRoundness => self.roundness = value,
            KeyProperty::MaskFeather => self.feather = value,
            _ => {}
        }
    }

    /// Every number back in its range, a number that is not one replaced
    /// by a new mask's.
    pub fn tidy(self) -> ClipMask {
        let fresh = ClipMask::of(self.shape);
        let mut out = self;
        for property in KeyProperty::MASK {
            let value = self.get(property).filter(|value| value.is_finite());
            let value = value.or_else(|| fresh.get(property)).unwrap_or(0.0);
            out.set(property, value);
        }
        out
    }

    /// The engine's mask with these numbers.
    pub fn engine(&self) -> concat_core::mask::ShapeMask {
        concat_core::mask::ShapeMask {
            shape: self.shape.engine(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            rotation: self.rotation,
            roundness: self.roundness,
            feather: self.feather,
            invert: self.invert,
        }
    }
}

/// Which property a user-set key belongs to.
///
/// Five of the first six are the picture's placement and the sixth is the
/// mix's; the seven after them are the mask's numbers. They are one
/// enum because a key is a key - the panel that sets them, the commands that
/// carry them and the document that stores them do not care which side of
/// the clip a value ends up on, and only the thing that finally reads them
/// does.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyProperty {
    /// `Clip::scale`.
    Scale,
    /// `Clip::offset_x`.
    OffsetX,
    /// `Clip::offset_y`.
    OffsetY,
    /// `Clip::rotation`.
    Rotation,
    /// `Clip::opacity`.
    Opacity,
    /// `Clip::volume`.
    Volume,
    /// `ClipMask::x`.
    MaskX,
    /// `ClipMask::y`.
    MaskY,
    /// `ClipMask::width`.
    MaskWidth,
    /// `ClipMask::height`.
    MaskHeight,
    /// `ClipMask::rotation`.
    MaskRotation,
    /// `ClipMask::roundness`.
    MaskRoundness,
    /// `ClipMask::feather`.
    MaskFeather,
}

impl KeyProperty {
    /// The name this property carries in a document and across the export
    /// boundary. Matches the `ExportKey::property` vocabulary.
    pub fn name(self) -> &'static str {
        match self {
            KeyProperty::Scale => "scale",
            KeyProperty::OffsetX => "offsetX",
            KeyProperty::OffsetY => "offsetY",
            KeyProperty::Rotation => "rotation",
            KeyProperty::Opacity => "opacity",
            KeyProperty::Volume => "volume",
            KeyProperty::MaskX => "maskX",
            KeyProperty::MaskY => "maskY",
            KeyProperty::MaskWidth => "maskWidth",
            KeyProperty::MaskHeight => "maskHeight",
            KeyProperty::MaskRotation => "maskRotation",
            KeyProperty::MaskRoundness => "maskRoundness",
            KeyProperty::MaskFeather => "maskFeather",
        }
    }

    /// The property of that name, or None.
    pub fn from_name(name: &str) -> Option<KeyProperty> {
        Some(match name {
            "scale" => KeyProperty::Scale,
            "offsetX" => KeyProperty::OffsetX,
            "offsetY" => KeyProperty::OffsetY,
            "rotation" => KeyProperty::Rotation,
            "opacity" => KeyProperty::Opacity,
            "volume" => KeyProperty::Volume,
            "maskX" => KeyProperty::MaskX,
            "maskY" => KeyProperty::MaskY,
            "maskWidth" => KeyProperty::MaskWidth,
            "maskHeight" => KeyProperty::MaskHeight,
            "maskRotation" => KeyProperty::MaskRotation,
            "maskRoundness" => KeyProperty::MaskRoundness,
            "maskFeather" => KeyProperty::MaskFeather,
            _ => return None,
        })
    }

    /// Every property that can be keyed, in the order a panel lists them.
    pub const ALL: [KeyProperty; 13] = [
        KeyProperty::Scale,
        KeyProperty::OffsetX,
        KeyProperty::OffsetY,
        KeyProperty::Rotation,
        KeyProperty::Opacity,
        KeyProperty::Volume,
        KeyProperty::MaskX,
        KeyProperty::MaskY,
        KeyProperty::MaskWidth,
        KeyProperty::MaskHeight,
        KeyProperty::MaskRotation,
        KeyProperty::MaskRoundness,
        KeyProperty::MaskFeather,
    ];

    /// The mask's numbers: the properties a clip's mask carries.
    pub const MASK: [KeyProperty; 7] = [
        KeyProperty::MaskX,
        KeyProperty::MaskY,
        KeyProperty::MaskWidth,
        KeyProperty::MaskHeight,
        KeyProperty::MaskRotation,
        KeyProperty::MaskRoundness,
        KeyProperty::MaskFeather,
    ];

    /// Whether this is one of the mask's numbers.
    pub fn is_mask(self) -> bool {
        KeyProperty::MASK.contains(&self)
    }
}

/// How a key is approached from the one before it: a CSS timing function's
/// two control points, `[x1, y1, x2, y2]`.
///
/// The document's spelling of `concat_core::animate::Ease`, which is what it
/// becomes. Four numbers rather than a named shape because the curve editor
/// hands people a bezier to drag and the four named shapes are only its
/// preset chips - see `KeyEase::LINEAR` and friends.
///
/// Serialised as a bare array: `"ease": [0.42, 0, 0.58, 1]`. Documents
/// written before the curve editor spell it `"linear"` / `"in"` / `"out"` /
/// `"inOut"` instead, and `from_value` still reads those.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(transparent)]
pub struct KeyEase(pub [f64; 4]);

impl<'de> Deserialize<'de> for KeyEase {
    /// Either spelling, and a straight line for anything else: the
    /// reader's standing rule is that a hand-edited file degrades to
    /// something openable, and a key that still moves is better than one
    /// that fails its clip.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Name(String),
            Points(Vec<f64>),
        }
        let value = Value::deserialize(deserializer)?;
        Ok(match serde_json::from_value::<Wire>(value) {
            Ok(Wire::Name(name)) => KeyEase::from_name(&name),
            Ok(Wire::Points(points)) if points.len() == 4 => {
                KeyEase([points[0], points[1], points[2], points[3]]).sane()
            }
            _ => KeyEase::LINEAR,
        })
    }
}

impl Default for KeyEase {
    fn default() -> Self {
        KeyEase::LINEAR
    }
}

impl KeyEase {
    /// A straight line.
    pub const LINEAR: KeyEase = KeyEase([0.0, 0.0, 1.0, 1.0]);
    /// Starts slow, arrives fast.
    pub const IN: KeyEase = KeyEase([0.42, 0.0, 1.0, 1.0]);
    /// Starts fast, arrives slow.
    pub const OUT: KeyEase = KeyEase([0.0, 0.0, 0.58, 1.0]);
    /// Slow at both ends.
    pub const IN_OUT: KeyEase = KeyEase([0.42, 0.0, 0.58, 1.0]);

    /// The four presets and what to call them, in the order the panel's
    /// chips sit in.
    pub const PRESETS: [(&'static str, KeyEase); 4] = [
        ("Linear", KeyEase::LINEAR),
        ("In", KeyEase::IN),
        ("Out", KeyEase::OUT),
        ("In · Out", KeyEase::IN_OUT),
    ];

    /// The ease named by a v1 document, or linear for a name this build has
    /// never heard of - a document naming something unknown should still
    /// open and still move.
    pub fn from_name(name: &str) -> KeyEase {
        match name {
            "in" => KeyEase::IN,
            "out" => KeyEase::OUT,
            "inOut" => KeyEase::IN_OUT,
            _ => KeyEase::LINEAR,
        }
    }

    /// The four numbers, with the two x values clamped where a legal timing
    /// function keeps them and anything unreadable falling back to linear.
    pub fn sane(self) -> KeyEase {
        let KeyEase([x1, y1, x2, y2]) = self;
        if ![x1, y1, x2, y2].iter().all(|n| n.is_finite()) {
            return KeyEase::LINEAR;
        }
        KeyEase([x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2])
    }

    /// Whether this is one of the presets, to within a hair. What lights a
    /// chip in the panel.
    pub fn is(self, other: KeyEase) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .all(|(a, b)| (a - b).abs() < 0.005)
    }
}

impl From<KeyEase> for concat_core::animate::Ease {
    /// The one conversion into what the engine plays. Sanitised on the way,
    /// so a hand-edited document cannot hand the solver an x outside `0..=1`,
    /// where a cubic bezier stops being a function of x and the Newton
    /// iteration stops converging.
    fn from(ease: KeyEase) -> Self {
        let KeyEase([x1, y1, x2, y2]) = ease.sane();
        concat_core::animate::Ease::new(x1, y1, x2, y2)
    }
}

/// One user-set key: a property, a point in the clip, and the value there.
///
/// The value is *absolute* - the number the inspector shows, in the
/// property's own units - and not the relative factor the engine's
/// `animate::Key` carries. Storing what the user typed is what keeps a key
/// meaning the same thing after the clip's own scale or gain is changed
/// underneath it; the conversion to relative happens on the way out, in
/// `concat_export::flatten::export_keys`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipKey {
    /// Which property.
    pub property: KeyProperty,
    /// Where in the clip, as a fraction of its timeline length, `0..=1`.
    pub at: f64,
    /// The value there, in the property's own units.
    pub value: f64,
    /// How this key is approached from the previous one.
    #[serde(default)]
    pub ease: KeyEase,
}

/// How near two keys on one property have to be to count as the same key.
///
/// A fraction and not a duration, because that is what `at` is. Two
/// thousandths of a clip is under a frame for anything up to about twenty
/// seconds, which is the length where "the playhead is on that key" stops
/// being a question a user can answer by looking.
pub const KEY_EPSILON: f64 = 0.002;

/// One point of a speed curve.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedPoint {
    /// Where in the clip, as a fraction of its timeline length, 0..=1.
    pub at: f64,
    /// Source seconds per timeline second there.
    pub speed: f64,
    /// How fast the speed is changing there, speed per unit of `at`, for a
    /// curve with smooth bends: present on every point of such a curve and
    /// absent on every point of one joined by straight lines. See
    /// `concat_core::SpeedCurve`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope: Option<f64>,
}

/// A clip's Enhance, once it has a copy: see [`Clip::enhanced`].
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Enhanced {
    /// The bin item the clip was cut from.
    pub original: String,
    /// The bin item holding the enhanced copy.
    pub copy: String,
    /// Whether the clip shows the copy.
    pub on: bool,
    /// Seconds into the original the copy starts at: a copy of the span the
    /// clip covers, rather than of the whole file, starts partway in. The
    /// clip's in-point is in the copy's seconds while it shows the copy, so
    /// switching between the two moves it by this much and the same moment
    /// stays on screen. Zero, and left out of the document, for a copy of
    /// the whole file.
    #[serde(default, skip_serializing_if = "is_zero_seconds")]
    pub offset: f64,
}

fn is_zero_seconds(seconds: &f64) -> bool {
    *seconds == 0.0
}

/// A transition on the cut into a clip.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    /// Which transition from the catalogue, e.g. "cross-fade".
    pub id: String,
    /// Seconds the transition covers.
    #[serde(default = "unity")]
    pub duration: f64,
    /// The package's knobs as set on this cut, by key; a knob left out is
    /// at its default. Empty for every transition saved before knobs could
    /// be set, which play exactly as they did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, f64>,
}

/// How a title's lines sit within their block, and which point of the block
/// the clip's position pins: a centred title is placed by its middle, a
/// left-aligned one by its block's left edge and a right-aligned one by its
/// right edge. Typing more into a left-aligned title grows it to the right
/// and leaves its left edge where it was, as alignment means everywhere.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    /// Lines share a left edge, which is where the clip's position is.
    Left,
    /// Lines are centred on each other and on the clip's position - the
    /// default, and what the reader falls back to for an unrecognised value.
    Center,
    /// Lines share a right edge, which is where the clip's position is.
    Right,
}

/// Which figure a shape clip draws. The names are written into project
/// files, so they are stable for ever.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShapeKind {
    /// Four equal sides; the default, and what the reader falls back to.
    #[default]
    Square,
    /// A disc.
    Circle,
    /// Equilateral, point up.
    Triangle,
    /// A slanted rectangle, leaning right.
    Parallelogram,
    /// A rectangle narrower at the top.
    Trapezoid,
    /// A horizontal rule, `stroke_width` thick.
    Line,
    /// A horizontal rule with a head on its right end.
    Arrow,
    /// Five points, one up.
    Star,
    /// Two rounded lobes over a point.
    Heart,
    /// Six equal sides, flat at the top and bottom.
    Hexagon,
    /// A square stood on its corner, taller than wide.
    Diamond,
}

impl ShapeKind {
    /// The name a document writes, and what a library payload carries.
    pub fn id(self) -> &'static str {
        match self {
            ShapeKind::Square => "square",
            ShapeKind::Circle => "circle",
            ShapeKind::Triangle => "triangle",
            ShapeKind::Parallelogram => "parallelogram",
            ShapeKind::Trapezoid => "trapezoid",
            ShapeKind::Line => "line",
            ShapeKind::Arrow => "arrow",
            ShapeKind::Star => "star",
            ShapeKind::Heart => "heart",
            ShapeKind::Hexagon => "hexagon",
            ShapeKind::Diamond => "diamond",
        }
    }

    /// The figure `id` names, if this build knows it.
    pub fn parse(id: &str) -> Option<ShapeKind> {
        [
            ShapeKind::Square,
            ShapeKind::Circle,
            ShapeKind::Triangle,
            ShapeKind::Parallelogram,
            ShapeKind::Trapezoid,
            ShapeKind::Line,
            ShapeKind::Arrow,
            ShapeKind::Star,
            ShapeKind::Heart,
            ShapeKind::Hexagon,
            ShapeKind::Diamond,
        ]
        .into_iter()
        .find(|kind| kind.id() == id)
    }
}

/// How a shape clip is painted. Sizes are fractions of the frame's height,
/// as a title's are, so a shape composed against 1080p is the same shape at
/// 4K. A style arriving in a command needs only the fields it changes.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShapeStyle {
    /// The figure.
    #[serde(deserialize_with = "wire::shape_kind")]
    pub kind: ShapeKind,
    /// The figure's longer side, as a fraction of frame height.
    pub size: f64,
    /// The inside's colour as `#rrggbb[aa]`; empty for an outline alone.
    pub fill: String,
    /// The outline's colour, drawn when `stroke_width` is above zero. A
    /// line and an arrow are all stroke, drawn in this colour, and fall
    /// back to `fill` when it is empty.
    pub stroke: String,
    /// The outline's thickness as a fraction of frame height; zero for a
    /// figure with no outline. A line's and an arrow's own thickness.
    pub stroke_width: f64,
}

impl ShapeStyle {
    /// The default look of one figure: solid white, no outline.
    pub fn of(kind: ShapeKind) -> ShapeStyle {
        ShapeStyle {
            kind,
            ..ShapeStyle::default()
        }
    }

    /// Every number back in its range; see [`TextStyle::tidy`].
    pub fn tidy(mut self) -> ShapeStyle {
        fn finite(value: f64, fallback: f64) -> f64 {
            if value.is_finite() { value } else { fallback }
        }
        let base = ShapeStyle::default();
        self.size = finite(self.size, base.size).clamp(0.01, 2.0);
        self.stroke_width = finite(self.stroke_width, base.stroke_width).clamp(0.0, 0.5);
        self
    }
}

impl Default for ShapeStyle {
    fn default() -> ShapeStyle {
        ShapeStyle {
            kind: ShapeKind::Square,
            // A third of the frame's height: big enough to be the point of
            // the frame, small enough to leave the picture around it.
            size: 0.35,
            fill: "#ffffff".to_owned(),
            stroke: String::new(),
            // A line or an arrow is nothing but its stroke, so the default
            // is a visible rule and not zero; a filled figure ignores it
            // until it is given an outline colour.
            stroke_width: 0.012,
        }
    }
}

/// Display casing, independent of the editable source text.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextCase {
    /// Display all cased letters in uppercase.
    Upper,
    /// Display all cased letters in lowercase.
    Lower,
    /// Lowercase the text and capitalize sentence initials.
    Sentence,
    /// Preserve the editable source's capitalization.
    #[default]
    #[serde(other)]
    Original,
}

/// What a stretch of a title's words wears over the title's own look: each
/// field is an override, and one left out is the title's. Every word of a
/// title is the title's style until a run says otherwise, so a title with
/// no runs is exactly the title it always was.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunStyle {
    /// Fill colour as `#rrggbb`, over the title's `color`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// CSS-scale weight, 100..=900, over the title's `fontWeight`; bold is
    /// 700, regular 400.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<f64>,
    /// Italic or upright, over the title's `italic`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// Underlined or not, over the title's `underline`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// Struck through or not, over the title's `strikethrough`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    /// Size as a multiple of the title's `fontSize`, 0.1..=10: 1.5 is half
    /// as big again. Relative, not a size of its own, so a word made bigger
    /// stays bigger by as much when the whole title is resized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_scale: Option<f64>,
    /// Outline colour, over the title's `strokeColor`; shows where the
    /// title has an outline at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_color: Option<String>,
}

impl RunStyle {
    /// No override at all: the title's own look.
    pub fn is_empty(&self) -> bool {
        *self == RunStyle::default()
    }

    /// `over` laid on top of this one: what it says wins, what it leaves
    /// out stays as this one has it.
    pub fn and(&self, over: &RunStyle) -> RunStyle {
        RunStyle {
            color: over.color.clone().or_else(|| self.color.clone()),
            font_weight: over.font_weight.or(self.font_weight),
            italic: over.italic.or(self.italic),
            underline: over.underline.or(self.underline),
            strikethrough: over.strikethrough.or(self.strikethrough),
            font_scale: over.font_scale.or(self.font_scale),
            stroke_color: over
                .stroke_color
                .clone()
                .or_else(|| self.stroke_color.clone()),
        }
    }
}

/// A stretch of a title's words with a look of its own: some words in
/// another colour, one in bold. `start` and `end` count characters - Unicode
/// scalar values, what `str::chars` yields - into the title's `content`,
/// not bytes, so a caller in any language counts them the way it counts a
/// string; `end` is one past the last. Kept sorted, apart and non-empty;
/// see `TextStyle::style_range` and `TextStyle::edit_content`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRun {
    /// The first character the look covers.
    pub start: usize,
    /// One past the last.
    pub end: usize,
    /// The look.
    #[serde(flatten)]
    pub style: RunStyle,
}

/// A title's styling. Sizes are fractions of the frame, so a title composed
/// against 1080p lands correctly exported at 4K. A style arriving in a
/// command needs only the fields it changes; the rest are the default's, so
/// a caller can say `{ "content": "Hello" }` and get a title that looks like
/// one the window would place.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextStyle {
    /// The words themselves, newlines included. The clip's display name is
    /// snapshotted from the first non-empty line.
    pub content: String,
    /// CSS-style family name, quotes included where the name needs them,
    /// e.g. `"Hanken Grotesk"`. May name a [`CustomFont`] the user added.
    pub font_family: String,
    /// Cap height as a fraction of frame height.
    pub font_size: f64,
    /// CSS-scale weight, 100..=900; the reader clamps hand-edited values
    /// into that range.
    pub font_weight: f64,
    /// Italic when true. A style flag, not a separate face.
    pub italic: bool,
    /// Case is applied for painting; the editable source stays intact.
    pub text_case: TextCase,
    /// Draw an underline using the selected face's metrics.
    pub underline: bool,
    /// Draw a strike through the text using the selected face's metrics.
    pub strikethrough: bool,
    /// Set top to bottom, a column per line with the first on the right,
    /// each letter on its side. The alignment then reads down the frame:
    /// left is the top, right the bottom. Off by default.
    pub vertical: bool,
    /// The plate's outline: empty for a box with `background_radius`
    /// corners; "speech", "oval", "thought", "cloud", "burst", "banner" or
    /// "tag" for a bubble drawn round the words. An unknown name is a box.
    pub background_shape: String,
    /// A line round the plate in this colour, `#rrggbb[aa]`; empty for none.
    pub background_outline: String,
    /// Fill colour as a CSS hex string, e.g. "#ffffff".
    pub color: String,
    /// A second fill colour, `#rrggbb[aa]`: the words then run from `color`
    /// at the top of the block to this at the bottom. Empty - the default -
    /// is one colour.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gradient: String,
    /// Line alignment within the block; see [`TextAlign`].
    #[serde(deserialize_with = "wire::text_align")]
    pub align: TextAlign,
    /// Opacity of the whole title in 0..=1, multiplied with the clip's own
    /// opacity.
    pub opacity: f64,
    /// Outline thickness as a fraction of frame height. Zero - the default -
    /// means no stroke.
    pub stroke_width: f64,
    /// Outline colour, only visible when `stroke_width` is non-zero.
    pub stroke_color: String,
    /// A drop shadow for legibility over footage. On by default.
    pub shadow: bool,
    /// A solid background behind the text, `#rrggbb[aa]`; its alpha is the
    /// background's opacity. Empty string for none. The painter and older
    /// comments call it the plate.
    pub background: String,
    /// The background's corner radius as a fraction of frame height, so a
    /// title composed against 1080p keeps its corners at 4K. The default is
    /// the rounding every background wore before it had a dial - 15 % of
    /// the default size's em - and zero is square.
    pub background_radius: f64,
    /// The air between the words and the background's left and right
    /// edges, as a fraction of frame height, on an axis the words size
    /// themselves: a box with a width is exactly that wide. The default
    /// is the air every background had before it was a dial, 35 % of the
    /// default size's em.
    pub background_padding_x: f64,
    /// The same above and below; 20 % of the default em by default.
    pub background_padding_y: f64,
    /// Baseline spacing as a multiple of the font size; the reader floors it
    /// at 0.5 so lines cannot collapse onto each other.
    pub line_height: f64,
    /// Extra letter spacing, in the same frame-height fractions as
    /// `font_size`. Zero is the font's natural fit.
    pub tracking: f64,
    /// The widest a line may run, as a fraction of frame width, before its
    /// words wrap onto the next; the stage's side grips set it. Zero - the
    /// default - is no limit: a line is as long as its words. With a limit
    /// the block is a box exactly that wide, plate included, and the lines
    /// align inside it.
    pub max_width: f64,
    /// The box's height as a fraction of frame height; the stage's top and
    /// bottom grips set it, and the inspector's Height field. Zero - the
    /// default - is the words' own height. With a height the block is a
    /// box exactly that tall, the words centred in it, so a lower third
    /// can be a band of a fixed size whatever is written on it.
    /// https://github.com/jub0t/Concat/issues/119
    pub max_height: f64,
    /// Stretches of the words with a look of their own over the rest of
    /// this style - a word in another colour, in bold, bigger. Empty for a
    /// title in one look, and then not written at all, so a document
    /// without runs is the document it always was and an older build reads
    /// a document with them as the title in its own look.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "wire::list")]
    pub runs: Vec<TextRun>,
}

impl TextStyle {
    /// The words as they are painted: the content in the style's case,
    /// leaving the content itself - what is typed, saved and exported as
    /// subtitles - as it was written. See [`TextStyle::display`] for the
    /// runs that go with it.
    pub fn display_content(&self) -> String {
        self.display().0
    }

    /// Every number pulled into the range a title can be drawn at: a
    /// hand-edited zero size would render an invisible title, and lines
    /// cannot collapse onto each other.
    pub fn tidy(mut self) -> TextStyle {
        fn finite(value: f64, fallback: f64) -> f64 {
            if value.is_finite() { value } else { fallback }
        }
        let base = TextStyle::default();
        self.font_size = finite(self.font_size, base.font_size).clamp(0.01, 1.0);
        self.font_weight = finite(self.font_weight, base.font_weight).clamp(100.0, 900.0);
        self.opacity = finite(self.opacity, base.opacity).clamp(0.0, 1.0);
        self.stroke_width = finite(self.stroke_width, base.stroke_width).max(0.0);
        // Lines are a few em apart; a huge spacing puts the baseline past any
        // finite transform and the text stops being drawable at all.
        self.line_height = finite(self.line_height, base.line_height).clamp(0.5, 20.0);
        self.tracking = finite(self.tracking, base.tracking).clamp(-1.0, 1.0);
        self.max_width = finite(self.max_width, base.max_width).max(0.0);
        self.max_height = finite(self.max_height, base.max_height).max(0.0);
        self.background_radius = finite(self.background_radius, base.background_radius).max(0.0);
        self.background_padding_x =
            finite(self.background_padding_x, base.background_padding_x).max(0.0);
        self.background_padding_y =
            finite(self.background_padding_y, base.background_padding_y).max(0.0);
        self.tidy_runs();
        self
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            content: "Your text".to_owned(),
            // The face Concat ships (`concat_text::BUNDLED_FAMILY`), so a
            // title made without one - by the API, a template, the agent -
            // is drawn in it everywhere rather than in a fallback.
            font_family: "Hanken Grotesk".to_owned(),
            font_size: 0.09,
            font_weight: 700.0,
            italic: false,
            text_case: TextCase::Original,
            underline: false,
            strikethrough: false,
            vertical: false,
            background_shape: String::new(),
            background_outline: String::new(),
            color: "#ffffff".to_owned(),
            gradient: String::new(),
            align: TextAlign::Center,
            opacity: 1.0,
            stroke_width: 0.0,
            stroke_color: "#000000".to_owned(),
            shadow: true,
            background: String::new(),
            background_radius: 0.0135,
            background_padding_x: 0.0315,
            background_padding_y: 0.018,
            line_height: 1.2,
            tracking: 0.0,
            max_width: 0.0,
            max_height: 0.0,
            runs: Vec::new(),
        }
    }
}

/// Reading with tolerance. The document reader's standing rule is that a
/// hand-edited or older file degrades to something openable: a list keeps
/// the entries that parse and drops the rest, an optional keeps a value
/// that parses and is otherwise nothing, and a kind this build has never
/// heard of falls back to the plainest one. Every helper reads a
/// [`serde_json::Value`] first, so nothing here can fail the whole load.
pub(crate) mod wire {
    use std::collections::BTreeMap;

    use serde::de::DeserializeOwned;
    use serde::{Deserialize, Deserializer};
    use serde_json::Value;

    use super::{
        Background, ClipKind, ColorSpace, MaskShape, MediaKind, ParamKey, ShapeKind, TextAlign,
    };

    /// The entries of a list that parse, in order; not a list at all is
    /// an empty one.
    pub fn list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(match value {
            Value::Array(items) => items
                .into_iter()
                .filter_map(|item| serde_json::from_value(item).ok())
                .collect(),
            _ => Vec::new(),
        })
    }

    /// [`list`], as an optional that is none when nothing parsed.
    pub fn maybe_list<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        let items: Vec<T> = list(deserializer)?;
        Ok((!items.is_empty()).then_some(items))
    }

    /// A value that parses, or nothing.
    pub fn maybe<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).ok())
    }

    /// An effect's parameter keys: a run per parameter name, each run the
    /// keys of it that parse, runs with none dropped.
    pub fn runs<'de, D>(deserializer: D) -> Result<BTreeMap<String, Vec<ParamKey>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let Value::Object(runs) = value else {
            return Ok(BTreeMap::new());
        };
        Ok(runs
            .into_iter()
            .filter_map(|(name, run)| {
                let keys: Vec<ParamKey> = match run {
                    Value::Array(items) => items
                        .into_iter()
                        .filter_map(|item| serde_json::from_value(item).ok())
                        .collect(),
                    _ => Vec::new(),
                };
                (!keys.is_empty()).then_some((name, keys))
            })
            .collect())
    }

    /// A clip kind by name, video for a name this build does not know.
    pub fn clip_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ClipKind, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or(ClipKind::Video))
    }

    /// A media kind by name, video for a name this build does not know.
    pub fn media_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<MediaKind, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or(MediaKind::Video))
    }

    /// A colour space by name, SDR for one this build does not know.
    pub fn color_space<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ColorSpace, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
    }

    /// A text alignment by name, centred for one this build does not know.
    pub fn text_align<'de, D: Deserializer<'de>>(deserializer: D) -> Result<TextAlign, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or(TextAlign::Center))
    }

    /// A background that parses, tidied, or black for one this build does
    /// not know - a kind from a newer build opens as no background rather
    /// than not at all.
    pub fn background<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Background, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value::<Background>(value)
            .map(Background::tidy)
            .unwrap_or_default())
    }

    /// A shape by name, a square for one this build does not know.
    pub fn shape_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ShapeKind, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
    }

    /// A mask's shape, or a circle for one this build does not know.
    pub fn mask_shape<'de, D: Deserializer<'de>>(deserializer: D) -> Result<MaskShape, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
    }
}

/// The ranges a clip's numbers are held in. One set, used by every
/// command that sets a value and by the document reader through
/// [`Clip::tidy`], so a file and an edit can never disagree about what is
/// in range.
pub mod ranges {
    /// The shortest a clip can be: one frame at sixty.
    pub const MIN_CLIP_DURATION: f64 = 1.0 / 60.0;
    /// The furthest a clip may start, the longest it may run, and the
    /// deepest an in-point or a fade may reach, in seconds: a hundred
    /// hours. No cut is that long; a hand-edited `1e300` was, and its
    /// frame number overflowed the export's arithmetic.
    pub const MAX_TIME: f64 = 360_000.0;
    /// The engine's speed range (concat-media `SPEED_RANGE`), verbatim.
    pub const MIN_SPEED: f64 = 0.0625;
    /// The top of the engine's speed range.
    pub const MAX_SPEED: f64 = 16.0;
    /// The smallest a picture can be scaled to.
    pub const MIN_SCALE: f64 = 0.05;
    /// The largest a picture can be scaled to.
    pub const MAX_SCALE: f64 = 8.0;
    /// How far a picture may be pulled along one axis: a tenth to ten
    /// times its fitted extent, which covers every squash and every banner.
    pub const MIN_STRETCH: f64 = 0.1;
    /// The most a picture may be stretched along one axis.
    pub const MAX_STRETCH: f64 = 10.0;
    /// How far off centre a picture may be moved, in frame widths.
    pub const MAX_OFFSET: f64 = 3.0;
    /// A transition can be no shorter than this, in seconds.
    pub const MIN_TRANSITION: f64 = 0.1;

    /// A rotation kept in (-180, 180] so a full drag never accumulates
    /// turns.
    pub fn wrap_rotation(degrees: f64) -> f64 {
        let wrapped = ((degrees % 360.0) + 540.0) % 360.0 - 180.0;
        if wrapped == -180.0 { 180.0 } else { wrapped }
    }
}
