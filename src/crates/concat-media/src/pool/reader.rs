// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Per-file decoder reader and probed media facts.

use std::path::Path;
use std::sync::Arc;

use concat_core::frame::Frame;
use concat_core::time::{FrameRate, Rational};

use crate::decode::{ColorRange, DecodeOptions, Decoder, FrameSource, SeekableSource};
use crate::error::Result;

/// One warm reader: a decoder plus where its *next* frame will land.
pub(super) struct Reader {
    decoder: Decoder,
    /// The frame index `next_frame` will produce, in the media's own rate,
    /// or `i64::MIN` right after a seek, when only the timestamps know.
    pub(super) next_index: i64,
    /// The last frame handed out since the last seek, and its index.
    pub(super) last: Option<(i64, Arc<Frame>)>,
    /// A frame decoded past a target that had no frame of its own, and its
    /// index: handed out next, before anything more is decoded.
    pub(super) ahead: Option<(i64, Arc<Frame>)>,
}

impl Reader {
    pub(super) fn open(
        path: &Path,
        width: u32,
        height: u32,
        chain: Option<&str>,
        pre: Option<&str>,
        range: Option<ColorRange>,
        deep: bool,
        rate: FrameRate,
        still: bool,
        index: i64,
    ) -> Result<Self> {
        // Unpaced, so every source frame comes out with its own timestamp
        // and the index is read from that; a seek lands on the keyframe at
        // or before the target and the pull rolls forward from there.
        let mut options = DecodeOptions::default()
            .starting_at(rate.time_of_frame(index))
            .scaled_to(width, height)
            .in_range(range)
            .deep(deep);
        if still {
            // One frame, served for every time, and never sought: a seek
            // on a single-image JPEG leaves FFmpeg's image demuxer with
            // nothing left to read, so the picture would never come back.
            // Repeating keeps the frame coming after the end instead.
            options = options.repeating();
        }
        if let Some(chain) = chain {
            options = options.filtered(chain);
        }
        if let Some(pre) = pre {
            options = options.prefiltered(pre);
        }
        let decoder = Decoder::open(path, &options)?;
        Ok(Self {
            decoder,
            next_index: i64::MIN,
            last: None,
            ahead: None,
        })
    }

    /// The next frame and its index, and whether it was decoded just now
    /// rather than kept from a pull that went past it.
    pub(super) fn next_frame(&mut self, rate: FrameRate) -> Result<Option<(i64, Arc<Frame>, bool)>> {
        if let Some((index, frame)) = self.ahead.take() {
            self.next_index = index + 1;
            return Ok(Some((index, frame, false)));
        }
        let Some(frame) = self.decoder.next_frame()? else {
            return Ok(None);
        };
        // The decoder says where the frame really sits; a half-frame nudge
        // keeps exact boundary timestamps from rounding down a frame.
        let index = self
            .decoder
            .position()
            .map(|position| rate.frame_at(position + rate.frame_duration() / Rational::from_int(2)))
            .unwrap_or(self.next_index.max(0));
        self.next_index = index + 1;
        Ok(Some((index, Arc::new(frame), true)))
    }

    pub(super) fn seek(&mut self, rate: FrameRate, index: i64) -> Result<()> {
        self.decoder.seek(rate.time_of_frame(index))?;
        self.next_index = i64::MIN;
        self.last = None;
        self.ahead = None;
        Ok(())
    }

    /// The frame on screen at `target` when no frame has that index: the
    /// last one handed out, when it is before the target and the frame
    /// kept after it is past the target. A variable-rate stream has no
    /// frame for the length of a still stretch, and every index inside it
    /// is served from here without decoding anything.
    pub(super) fn held_at(&self, target: i64) -> Option<Arc<Frame>> {
        match (&self.last, &self.ahead) {
            (Some((before, frame)), Some((after, _))) if *before <= target && target < *after => {
                Some(Arc::clone(frame))
            }
            _ => None,
        }
    }
}

/// The media facts the pool needs per file, probed once.
pub(super) struct MediaFacts {
    pub(super) rate: FrameRate,
    /// A still image: one frame, served for every requested time.
    pub(super) still: bool,
    /// Whole frames the container claims to hold, when it states a duration.
    /// Requests past this clamp to the last frame *before* any seek happens -
    /// a seek past the end produces zero frames, not an error and not a
    /// picture.
    pub(super) frames: Option<i64>,
    /// The picture's displayed size, for a file with one: what the levels
    /// are halvings of.
    pub(super) size: Option<(u32, u32)>,
}

impl MediaFacts {
    /// The frame on screen at `time`: index zero for a still, and never
    /// past the last frame the container claims. A clip can outlive its
    /// media - an end-trim past the file's length - and the honest picture
    /// for any time past the end is the last frame.
    pub(super) fn index_at(&self, time: Rational) -> i64 {
        if self.still {
            return 0;
        }
        let mut target = self.rate.frame_at(time).max(0);
        if let Some(frames) = self.frames {
            target = target.min((frames - 1).max(0));
        }
        target
    }
}

