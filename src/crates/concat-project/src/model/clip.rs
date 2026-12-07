// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Clip kinds, clip document data, and clip-local editing invariants.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    AppliedFilter, Background, ClipKey, ClipMask, Crop, Cutout, Enhanced, Framing,
    KeyEase, KeyProperty, ParamKey, ShapeStyle, SpeedPoint, Stabilize,
    TextStyle, Transition, KEY_EPSILON, framing_scale, is_false, is_unity, ranges, unity, wire,
};

/// What a clip can be - wider than [`super::MediaKind`] because a text clip has no
/// file behind it; it *is* its own content.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    /// A cut of a video media item.
    Video,
    /// A cut of audio - either audio media or sound detached from a video.
    Audio,
    /// A placed still.
    Image,
    /// A title. No media behind it; the content lives in [`Clip::text`].
    Text,
    /// A treatment over everything beneath it for as long as it runs - a
    /// look or an effect placed as a layer. No media behind it; the chain
    /// lives in [`Clip::video_effects`], its strength in [`Clip::opacity`]
    /// and its ramps in the fades.
    Layer,
    /// A treatment of the sound for as long as it runs: its chain, in
    /// [`Clip::filters`], works on the mix of everything audible over its
    /// span - a voice changer, a room or a telephone over the whole
    /// soundtrack, not one clip of it. No media behind it; how much of the
    /// treated sound replaces the untreated is [`Clip::opacity`], the
    /// strength a picture layer has, and its ramps are the fades. A kind of
    /// its own rather than a flag on [`ClipKind::Layer`], so it stays what
    /// it is with its chain emptied, and a build that predates it leaves it
    /// out as a clip it cannot play rather than reading it as a picture
    /// layer that treats nothing.
    #[serde(rename = "soundLayer")]
    SoundLayer,
    /// A shape: a square, a circle, an arrow, drawn over the picture. No
    /// media behind it; what it is and how it is painted lives in
    /// [`Clip::shape`], and it is placed and scaled like a still.
    Shape,
}

impl ClipKind {
    /// True for the kinds that put pixels on screen.
    pub fn is_visual(self) -> bool {
        matches!(self, ClipKind::Video | ClipKind::Image)
    }
}


/// One placed piece of a timeline: a stretch of media (or a title) with its
/// timing, mix, transform, and effects. Everything an edit decision touches
/// lives here, which is why most commands are clip commands.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Clip {
    /// Minted by the editor ("c1", "c2", ...); how every command names its
    /// target. Survives splits - the head keeps the id - and merges.
    pub id: String,
    /// The lane this clip sits on. Always a track of the same timeline; the
    /// reader drops clips whose track vanished.
    pub track_id: String,
    /// Empty for a text clip, which has no file behind it.
    pub media_id: String,
    /// Display label. Snapshotted from the media's name (or a title's first
    /// line) at creation, then the user's to change.
    pub name: String,
    /// What this clip renders as. Follows the media's kind, and is rewritten
    /// when a template slot is filled with a different kind of file.
    #[serde(deserialize_with = "wire::clip_kind")]
    pub kind: ClipKind,
    /// Seconds from the start of the timeline.
    pub start: f64,
    /// Seconds of timeline the clip occupies. Source seconds divided by
    /// `speed`; never below a sixtieth of a second.
    pub duration: f64,
    /// In-point: how far into the media the clip starts.
    pub source_start: f64,
    /// Linear gain, 1 being unity.
    pub volume: f64,
    /// Seconds of audio ramp-in from silence at the head. Zero for none.
    pub fade_in: f64,
    /// Seconds of audio ramp-out to silence at the tail. Zero for none.
    pub fade_out: f64,
    /// Multiplier over the fitted size. 1 fills the frame, preserving aspect.
    pub scale: f64,
    /// Offset from centred, as a fraction of frame width / height.
    pub offset_x: f64,
    /// The vertical half of `offset_x`'s pair; positive moves down.
    pub offset_y: f64,
    /// Clockwise rotation in degrees, about the picture's centre.
    pub rotation: f64,
    /// A multiplier on the fitted width beyond `scale`, for a picture
    /// pulled wider or narrower than its aspect; 1 keeps the aspect.
    #[serde(default = "unity", skip_serializing_if = "is_unity")]
    pub stretch_x: f64,
    /// The same for the height.
    #[serde(default = "unity", skip_serializing_if = "is_unity")]
    pub stretch_y: f64,
    /// Blend strength over whatever is beneath, in 0..1.
    pub opacity: f64,
    /// Playback rate. 1 is normal. With a curve set this is the curve's
    /// mean, kept in step by the commands that set either.
    pub speed: f64,
    /// Speed as it changes over the clip: points of `(at, speed)`, `at` a
    /// fraction of the clip's timeline length. None is the constant rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe_list")]
    pub speed_curve: Option<Vec<SpeedPoint>>,
    /// The user's own keys, sorted by property and then by `at`. Empty is a
    /// clip whose properties are the constants above. A keyed property's
    /// keys travel absolutely: they replace the constant rather than ride
    /// on it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "wire::list")]
    pub keys: Vec<ClipKey>,
    /// Mirrored left to right.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_h: bool,
    /// Mirrored top to bottom.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_v: bool,
    /// How the picture's colour meets what is beneath it: "normal",
    /// "multiply", "screen", "add", "lighten", "darken", "overlay",
    /// "hardLight", "softLight", "colorBurn", "colorDodge", "linearBurn",
    /// "difference" or "exclusion" (see `concat_core::timeline::Blend`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blend: String,
    /// What is cut off each edge of the source before it is fitted, as
    /// fractions of the source's width and height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub crop: Option<Crop>,
    /// The background taken away by a mask rather than a key colour; see
    /// [`Cutout`]. Keying by colour is a package on `video_effects`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub cutout: Option<Cutout>,
    /// The shape that keeps part of the picture; see [`ClipMask`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub mask: Option<ClipMask>,
    /// The camera's shake taken out; see [`Stabilize`]. None is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub stabilize: Option<Stabilize>,
    /// Keep voices at their natural pitch when `speed` is not 1. On by
    /// default; off gives the tape-machine chipmunk/slow-motion sound.
    pub preserve_pitch: bool,
    /// Audio filters, in order - order is audible. On a sound layer, the
    /// chain it runs over the mix.
    #[serde(default)]
    #[serde(deserialize_with = "wire::list")]
    pub filters: Vec<AppliedFilter>,
    /// Video effects, in order - the visual sibling of `filters`.
    #[serde(default)]
    #[serde(deserialize_with = "wire::list")]
    pub video_effects: Vec<AppliedFilter>,
    /// Which of the media's audio streams this clip plays, by the stream's
    /// index in the file - see [`MediaItem::audio_tracks`]. None is the first
    /// in file order, which is every clip from before files with several
    /// were told apart and every clip of a file with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_stream: Option<u32>,
    /// True when a video clip's embedded audio is detached out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// On a detached audio clip: the video clip the sound came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached_from: Option<String>,
    /// The transition on the cut into this clip, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub transition_in: Option<Transition>,
    /// The clip's Enhance: the media it was cut from and the enhanced copy
    /// of it, and which of the two it shows. Absent until Enhance has made
    /// a copy; switching it off shows the original again without running
    /// the model a second time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub enhanced: Option<Enhanced>,
    /// The overlay, when this is a text clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub text: Option<TextStyle>,
    /// The figure, when this is a shape clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub shape: Option<ShapeStyle>,
    /// What fills the frame behind this clip's picture, over the
    /// timeline's [`Timeline::background`]: None follows the timeline's,
    /// and `Some(Background::None)` is black under a timeline that has one.
    /// Only a picture on the lowest picture lane has a background at all;
    /// see [`Timeline::background_of`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "wire::maybe")]
    pub background: Option<Background>,
    /// Fields this build does not know, kept so a document written by a
    /// newer or a different build round-trips through this one intact.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

/// One property's keys, as `(at, value, ease)` over `0..=1` of an old
/// length, re-anchored to the window `(a, b)` of that length; see
/// [`Clip::rewindow_keys`]. `value_at` is the ride over the old length.
fn rewindow(
    keys: impl Iterator<Item = (f64, f64, KeyEase)>,
    (a, b): (f64, f64),
    value_at: impl Fn(f64) -> f64,
) -> Vec<(f64, f64, KeyEase)> {
    let keys: Vec<(f64, f64, KeyEase)> = keys.collect();
    let span = b - a;
    let mut out = Vec::with_capacity(keys.len() + 2);
    let before = keys.iter().any(|(at, ..)| *at < a - KEY_EPSILON);
    if before {
        out.push((0.0, value_at(a), KeyEase::LINEAR));
    }
    let mut first_after: Option<KeyEase> = None;
    for (at, value, ease) in &keys {
        if *at < a - KEY_EPSILON {
            continue;
        }
        if *at > b + KEY_EPSILON {
            first_after.get_or_insert(*ease);
            continue;
        }
        out.push((((at - a) / span).clamp(0.0, 1.0), *value, *ease));
    }
    if let Some(ease) = first_after {
        out.push((1.0, value_at(b), ease));
    }
    out
}

impl Default for Clip {
    /// What a document entry starts from before its own fields land on
    /// it: [`Clip::blank`] with no id, on no track, one second of video.
    fn default() -> Self {
        Clip::blank("", "", ClipKind::Video, "clip", 0.0, 1.0)
    }
}

impl Clip {
    /// A clip with nothing set but what names and places it: unity gain,
    /// scale and speed, no fades, no effects, no keys. Every constructor
    /// starts here and sets the few fields its kind needs, so a field added
    /// to the model is added in one place.
    pub fn blank(
        id: impl Into<String>,
        track_id: impl Into<String>,
        kind: ClipKind,
        name: impl Into<String>,
        start: f64,
        duration: f64,
    ) -> Clip {
        Clip {
            id: id.into(),
            track_id: track_id.into(),
            media_id: String::new(),
            name: name.into(),
            kind,
            start: start.max(0.0),
            duration: duration.max(ranges::MIN_CLIP_DURATION),
            source_start: 0.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            scale: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            rotation: 0.0,
            stretch_x: 1.0,
            stretch_y: 1.0,
            opacity: 1.0,
            speed: 1.0,
            preserve_pitch: true,
            speed_curve: None,
            keys: Vec::new(),
            flip_h: false,
            flip_v: false,
            blend: String::new(),
            crop: None,
            cutout: None,
            mask: None,
            stabilize: None,
            filters: Vec::new(),
            video_effects: Vec::new(),
            audio_stream: None,
            muted: None,
            detached_from: None,
            transition_in: None,
            enhanced: None,
            text: None,
            shape: None,
            background: None,
            extra: Map::new(),
        }
    }

    /// Pulls every number back into the range a command would have held
    /// it to: the floors and ceilings in [`ranges`], the rotation wrapped,
    /// non-finite values replaced by their neutral, the crop and the cutout
    /// tidied, the keys sorted. What the document reader runs over a clip
    /// it has just read, so a hand-edited or older file holds nothing an
    /// edit could not have produced.
    pub fn tidy(mut self) -> Clip {
        use ranges::*;
        fn finite(value: f64, fallback: f64) -> f64 {
            if value.is_finite() { value } else { fallback }
        }
        self.start = finite(self.start, 0.0).clamp(0.0, MAX_TIME);
        self.duration = finite(self.duration, 1.0).clamp(MIN_CLIP_DURATION, MAX_TIME);
        self.source_start = finite(self.source_start, 0.0).clamp(0.0, MAX_TIME);
        self.volume = finite(self.volume, 1.0).max(0.0);
        self.fade_in = finite(self.fade_in, 0.0).clamp(0.0, MAX_TIME);
        self.fade_out = finite(self.fade_out, 0.0).clamp(0.0, MAX_TIME);
        self.scale = finite(self.scale, 1.0).clamp(MIN_SCALE, MAX_SCALE);
        self.offset_x = finite(self.offset_x, 0.0).clamp(-MAX_OFFSET, MAX_OFFSET);
        self.offset_y = finite(self.offset_y, 0.0).clamp(-MAX_OFFSET, MAX_OFFSET);
        self.rotation = wrap_rotation(finite(self.rotation, 0.0));
        self.stretch_x = finite(self.stretch_x, 1.0).clamp(MIN_STRETCH, MAX_STRETCH);
        self.stretch_y = finite(self.stretch_y, 1.0).clamp(MIN_STRETCH, MAX_STRETCH);
        self.opacity = finite(self.opacity, 1.0).clamp(0.0, 1.0);
        self.speed = finite(self.speed, 1.0).clamp(MIN_SPEED, MAX_SPEED);
        self.speed_curve = self.speed_curve.take().and_then(|points| {
            let points: Vec<SpeedPoint> = points
                .into_iter()
                .filter(|point| point.at.is_finite() && (0.0..=1.0).contains(&point.at))
                .map(|point| SpeedPoint {
                    at: point.at,
                    speed: finite(point.speed, 1.0).clamp(MIN_SPEED, MAX_SPEED),
                    slope: point.slope.filter(|slope| slope.is_finite()),
                })
                .collect();
            (!points.is_empty()).then_some(points)
        });
        self.crop = self
            .crop
            .take()
            .map(Crop::tidy)
            .filter(|crop| !crop.is_none());
        self.cutout = self.cutout.take().map(Cutout::tidy);
        self.mask = self.mask.take().map(ClipMask::tidy);
        self.stabilize = self.stabilize.take().map(Stabilize::tidy);
        if let Some(transition) = self.transition_in.as_mut() {
            transition.duration = finite(transition.duration, 1.0).max(MIN_TRANSITION);
            // A knob that is not a number would save as null and make the
            // project unreadable: it goes, and the knob is at its default.
            transition.params.retain(|_, value| value.is_finite());
        }
        self.keys
            .retain(|key| (0.0..=1.0).contains(&key.at) && key.value.is_finite());
        // A key holds what the field itself may hold. Rotation is the one
        // exception: a key past a full turn is a spin, and wrapping it
        // would take the spin away.
        for key in &mut self.keys {
            key.value = match key.property {
                KeyProperty::Scale => key.value.clamp(MIN_SCALE, MAX_SCALE),
                KeyProperty::Opacity => key.value.clamp(0.0, 1.0),
                KeyProperty::Volume => key.value.max(0.0),
                KeyProperty::OffsetX | KeyProperty::OffsetY => {
                    key.value.clamp(-MAX_OFFSET, MAX_OFFSET)
                }
                KeyProperty::Rotation => key.value,
                mask => ClipMask::clamp(mask, key.value),
            };
        }
        self.sort_keys();
        for chain in [&mut self.filters, &mut self.video_effects] {
            for entry in chain.iter_mut() {
                entry.sort_keys();
            }
        }
        self.text = self.text.take().map(TextStyle::tidy);
        self.shape = self.shape.take().map(ShapeStyle::tidy);
        self.background = self.background.take().map(Background::tidy);
        if self.muted == Some(false) {
            self.muted = None;
        }
        self
    }

    /// The clip's own constant for a keyable property - what the property is
    /// worth everywhere its track is silent.
    pub fn constant(&self, property: KeyProperty) -> f64 {
        match property {
            KeyProperty::Scale => self.scale,
            KeyProperty::OffsetX => self.offset_x,
            KeyProperty::OffsetY => self.offset_y,
            KeyProperty::Rotation => self.rotation,
            KeyProperty::Opacity => self.opacity,
            KeyProperty::Volume => self.volume,
            // A clip with no mask answers with a new one's numbers, so a
            // panel opening on it shows what the first shape will start at.
            mask => self.mask.unwrap_or_default().get(mask).unwrap_or_default(),
        }
    }

    /// The scale at which this clip's picture, from media `width` by
    /// `height` and through its crop, fits in or covers a `frame`, turned as
    /// it is at `at` (`0..=1` of the clip); see [`framing_scale`]. None for a
    /// clip that is not a picture, or a size nobody knows.
    pub fn framing_scale(
        &self,
        framing: Framing,
        media: (Option<u32>, Option<u32>),
        frame: (u32, u32),
        at: f64,
    ) -> Option<f64> {
        if !self.kind.is_visual() {
            return None;
        }
        let (width, height) = (f64::from(media.0?), f64::from(media.1?));
        let crop = self.crop.unwrap_or_default().tidy();
        let picture = (
            width * (1.0 - crop.left - crop.right),
            height * (1.0 - crop.top - crop.bottom),
        );
        let rotation = if self.is_keyed(KeyProperty::Rotation) {
            self.value_at(KeyProperty::Rotation, at)
        } else {
            self.rotation
        };
        framing_scale(
            framing,
            picture,
            (f64::from(frame.0), f64::from(frame.1)),
            rotation,
        )
    }

    /// Writes a keyable property the way an edit means it: the constant
    /// while the property has no keys, and once it rides, a key at `at`
    /// (`0..=1` of the clip), with the ease of the key behind it. A keyed
    /// property no longer reads its constant, so writing that would change
    /// nothing anyone could see.
    pub fn write_at(&mut self, property: KeyProperty, value: f64, at: f64) {
        if self.is_keyed(property) {
            let ease = self
                .keys_on(property)
                .rfind(|key| key.at < at)
                .map_or(KeyEase::LINEAR, |key| key.ease);
            self.set_key(property, at, value, ease);
            return;
        }
        match property {
            KeyProperty::Scale => self.scale = value,
            KeyProperty::OffsetX => self.offset_x = value,
            KeyProperty::OffsetY => self.offset_y = value,
            KeyProperty::Rotation => self.rotation = value,
            KeyProperty::Opacity => self.opacity = value,
            KeyProperty::Volume => self.volume = value,
            // The mask's numbers are the mask's; a number written on a
            // clip with none puts one on, the shape a new one starts as.
            mask => self
                .mask
                .get_or_insert_with(ClipMask::default)
                .set(mask, value),
        }
    }

    /// This property's keys, in order. Borrowed rather than collected: the
    /// caller is usually asking a question about them, not keeping them.
    pub fn keys_on(
        &self,
        property: KeyProperty,
    ) -> impl DoubleEndedIterator<Item = &ClipKey> + Clone {
        self.keys.iter().filter(move |key| key.property == property)
    }

    /// Whether this property is keyed at all. A property with keys is one
    /// the panel shows as animated, however few there are.
    pub fn is_keyed(&self, property: KeyProperty) -> bool {
        self.keys_on(property).next().is_some()
    }

    /// The index into `keys` of this property's key at `at`, within
    /// `KEY_EPSILON`, choosing the nearest when two are in reach.
    pub fn key_at(&self, property: KeyProperty, at: f64) -> Option<usize> {
        self.keys
            .iter()
            .enumerate()
            .filter(|(_, key)| key.property == property && (key.at - at).abs() <= KEY_EPSILON)
            .min_by(|(_, a), (_, b)| (a.at - at).abs().total_cmp(&(b.at - at).abs()))
            .map(|(index, _)| index)
    }

    /// This property's keys as the engine plays them.
    pub fn track_on(&self, property: KeyProperty) -> concat_core::animate::Track {
        concat_core::animate::Track::new(
            self.keys_on(property)
                .map(|key| concat_core::animate::Key {
                    at: key.at,
                    value: key.value,
                    ease: key.ease.into(),
                })
                .collect(),
        )
    }

    /// What a property is worth at `at`: its ride where it is keyed, and its
    /// constant where it is not.
    ///
    /// The same arithmetic the engine does, which is what makes a key put on
    /// where the ride already is change nothing on screen - and what lets a
    /// panel show the live value under the playhead without asking the
    /// renderer.
    pub fn value_at(&self, property: KeyProperty, at: f64) -> f64 {
        let constant = self.constant(property);
        if !self.is_keyed(property) {
            return constant;
        }
        self.track_on(property).value_at(at, constant)
    }

    /// The nearest key strictly before `at`, and the nearest strictly after.
    /// What the panel's two chevrons move the playhead to; `None` on a side
    /// is that chevron greyed out.
    pub fn keys_around(&self, property: KeyProperty, at: f64) -> (Option<f64>, Option<f64>) {
        let mut before: Option<f64> = None;
        let mut after: Option<f64> = None;
        for key in self.keys_on(property) {
            if key.at < at - KEY_EPSILON {
                before = Some(before.map_or(key.at, |seen: f64| seen.max(key.at)));
            } else if key.at > at + KEY_EPSILON {
                after = Some(after.map_or(key.at, |seen: f64| seen.min(key.at)));
            }
        }
        (before, after)
    }

    /// Sets a key, replacing whichever key on that property was already
    /// within `KEY_EPSILON` of `at`. Keeps `keys` sorted by property and
    /// then by `at`, which is what lets everything else read them in order
    /// without sorting first.
    pub fn set_key(&mut self, property: KeyProperty, at: f64, value: f64, ease: KeyEase) {
        if !at.is_finite() || !value.is_finite() {
            return;
        }
        let at = at.clamp(0.0, 1.0);
        match self.key_at(property, at) {
            Some(index) => {
                self.keys[index] = ClipKey {
                    property,
                    at,
                    value,
                    ease,
                }
            }
            None => self.keys.push(ClipKey {
                property,
                at,
                value,
                ease,
            }),
        }
        self.sort_keys();
    }

    /// Removes this property's key at `at`, if there is one. True when a key
    /// actually went.
    pub fn clear_key(&mut self, property: KeyProperty, at: f64) -> bool {
        match self.key_at(property, at) {
            Some(index) => {
                self.keys.remove(index);
                true
            }
            None => false,
        }
    }

    /// Takes every key off one property. True when there were any.
    pub fn clear_keys(&mut self, property: KeyProperty) -> bool {
        let before = self.keys.len();
        self.keys.retain(|key| key.property != property);
        self.keys.len() != before
    }

    /// Re-anchors every key - the clip's own and its effects' - after the
    /// clip's span changed, so each key stays at the instant of the picture
    /// it was set on.
    ///
    /// Keys are stored as fractions of the clip's length, which is the
    /// right unit for a preset and the wrong one for an edit: a split, a
    /// trim or a merge changes the length under them, and without this a
    /// fade over the first half of a clip becomes a fade over the first
    /// half of each piece. `old` is the length the keys were set against;
    /// `[from, to]` is the window of that length the clip now covers, in
    /// seconds from its old start. A window past either end of the old
    /// clip (a trim that extends it, a merge) simply spreads the keys over
    /// the longer span, where the ride holds its end values anyway.
    ///
    /// A key outside the window is replaced by one on the window's edge
    /// carrying the ride's value there, so the piece plays exactly what
    /// the whole played over that stretch, and a merge of the pieces gets
    /// the ride back.
    pub fn rewindow_keys(&mut self, old: f64, from: f64, to: f64) {
        let sane = old.is_finite() && old > 0.0 && to.is_finite() && to > from;
        if !sane {
            return;
        }
        let (a, b) = (from / old, to / old);
        for property in KeyProperty::ALL {
            if !self.is_keyed(property) {
                continue;
            }
            let ride = self.track_on(property);
            let constant = self.constant(property);
            let keys: Vec<ClipKey> = self.keys_on(property).copied().collect();
            let windowed = rewindow(
                keys.iter().map(|key| (key.at, key.value, key.ease)),
                (a, b),
                |x| ride.value_at(x, constant),
            );
            self.keys.retain(|key| key.property != property);
            self.keys
                .extend(windowed.into_iter().map(|(at, value, ease)| ClipKey {
                    property,
                    at,
                    value,
                    ease,
                }));
        }
        for link in self.filters.iter_mut().chain(self.video_effects.iter_mut()) {
            let names: Vec<String> = link.keys.keys().cloned().collect();
            for name in names {
                let ride = link.track_on(&name);
                let constant = link.params.get(&name).copied().unwrap_or(0.0);
                let keys: Vec<ParamKey> = link.keys_on(&name).to_vec();
                let windowed = rewindow(
                    keys.iter().map(|key| (key.at, key.value, key.ease)),
                    (a, b),
                    |x| ride.value_at(x, constant),
                );
                link.keys.insert(
                    name,
                    windowed
                        .into_iter()
                        .map(|(at, value, ease)| ParamKey { at, value, ease })
                        .collect(),
                );
            }
            link.sort_keys();
        }
        self.sort_keys();
    }

    /// Takes on the keys of `piece`, a clip that sat `offset` seconds
    /// after this one's start and has been merged into it: each of its
    /// keys lands at the same instant of the picture it marked, now
    /// measured over this clip's `duration`. Effect keys come across where
    /// the effect at the same position of the chain is the same effect.
    pub fn absorb_keys(&mut self, piece: &Clip, offset: f64) {
        let sane = self.duration.is_finite() && self.duration > 0.0;
        if !sane {
            return;
        }
        for key in &piece.keys {
            let at = (offset + key.at * piece.duration) / self.duration;
            self.set_key(key.property, at, key.value, key.ease);
        }
        for (mine, theirs) in self.filters.iter_mut().zip(piece.filters.iter()).chain(
            self.video_effects
                .iter_mut()
                .zip(piece.video_effects.iter()),
        ) {
            if mine.id != theirs.id {
                continue;
            }
            for (name, run) in &theirs.keys {
                for key in run {
                    let at = (offset + key.at * piece.duration) / self.duration;
                    mine.set_key(name, at, key.value, key.ease);
                }
            }
        }
    }

    /// Drops keys that are not finite or not in `0..=1`, then orders them.
    /// Called by everything that can put a key in, including the document
    /// reader, so a hand-edited file cannot produce an unsorted track.
    pub fn sort_keys(&mut self) {
        self.keys.retain(|key| {
            key.at.is_finite() && key.value.is_finite() && (0.0..=1.0).contains(&key.at)
        });
        self.keys.sort_by(|a, b| {
            (a.property as u8)
                .cmp(&(b.property as u8))
                .then_with(|| a.at.total_cmp(&b.at))
        });
    }
}

