// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Memory-mapped PCM cache reader and WAV data-chunk validation.

use std::path::Path;

use memmap2::Mmap;

/// Decoded audio: 16-bit little-endian stereo at [`super::PCM_RATE`] inside a WAV
/// container, memory-mapped from the cache file so the OS decides what stays
/// resident.
///
/// WAV rather than raw PCM so the cache files are ordinary audio files -
/// openable in anything, and self-describing if the format ever changes. The
/// header costs a one-time chunk walk here; the samples inside are the
/// identical bytes.
pub(super) struct Pcm {
    map: Mmap,
    /// Byte offset of the first sample - just past the `data` chunk header.
    start: usize,
    pub(super) frames: u64,
}

impl Pcm {
    pub(super) fn open(path: &Path) -> Result<Pcm, String> {
        let file = std::fs::File::open(path)
            .map_err(|error| format!("could not open {}: {error}", path.display()))?;
        // SAFETY: the cache file is written by our own decode, renamed into
        // place only when complete, and never modified afterwards; the sweep
        // deletes rather than truncates, and a deleted file's mapping stays
        // valid. Reads are bounds-checked against the mapped length.
        let map = unsafe { memmap2::Mmap::map(&file) }
            .map_err(|error| format!("could not map {}: {error}", path.display()))?;
        let (start, length) = wav_data_range(&map)
            .ok_or_else(|| format!("{} is not the wav this cache writes", path.display()))?;
        let frames = (length / 4) as u64;
        Ok(Pcm { map, start, frames })
    }

    /// One sample as a float in [-1, 1]. Out of range reads are silence,
    /// before the first frame as after the last.
    pub(super) fn sample(&self, frame: i64, channel: usize) -> f32 {
        let Ok(frame) = u64::try_from(frame) else {
            return 0.0;
        };
        if frame >= self.frames {
            return 0.0;
        }
        let at = self.start + (frame as usize * 2 + channel) * 2;
        let raw = i16::from_le_bytes([self.map[at], self.map[at + 1]]);
        f32::from(raw) / 32768.0
    }

    /// The bytes of `count` frames from `from`, as many as there are.
    pub(super) fn frames_bytes(&self, from: u64, count: u64) -> &[u8] {
        let from = from.min(self.frames);
        let to = from.saturating_add(count).min(self.frames);
        &self.map[self.start + from as usize * 4..self.start + to as usize * 4]
    }
}

/// Finds the samples inside a WAV file: byte offset of the `data` chunk's
/// payload and its usable length.
///
/// A plain chunk walk, not a format library: the file was written by our own
/// [`super::WavWriter`], so the only variability is which bookkeeping chunks precede
/// `data`. A `u32::MAX` size - what a writer that could not seek back would
/// leave - means the payload is simply the rest of the file.
pub(super) fn wav_data_range(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }

    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]);
        let payload = at + 8;

        if id == b"data" {
            let available = bytes.len() - payload;
            let length = if size == u32::MAX {
                available
            } else {
                (size as usize).min(available)
            };
            return Some((payload, length));
        }

        // A placeholder size on any other chunk means the walk cannot
        // continue - refuse rather than misread samples as headers.
        if size == u32::MAX {
            return None;
        }
        // Chunks are word-aligned; an odd size is followed by a pad byte.
        at = payload + size as usize + (size as usize & 1);
    }
    None
}

