// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The planar frame an export can hand to the encoder without a CPU colour
//! conversion. Produced by the GPU in `concat-render`, consumed by
//! `concat-media`; it lives here so neither has to depend on the other.

/// The levels a YUV frame is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvRange {
    /// Video range, 16-235 luma and 16-240 chroma.
    Limited,
    /// Full range, 0-255 everywhere.
    Full,
}

/// One 8-bit frame as NV12: a luma plane, then interleaved chroma (U, V) at
/// half resolution in both directions. Rows are `y_stride` (luma) and
/// `uv_stride` (chroma) bytes; the bytes past the visible width are padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nv12 {
    /// Visible width in pixels. Always even.
    pub width: u32,
    /// Visible height in pixels. Always even.
    pub height: u32,
    /// The levels the samples are in.
    pub range: YuvRange,
    /// Bytes from one luma row to the next.
    pub y_stride: usize,
    /// Bytes from one chroma row to the next.
    pub uv_stride: usize,
    /// The luma plane (`y_stride * height` bytes), then the chroma plane
    /// (`uv_stride * height / 2` bytes).
    pub data: Vec<u8>,
}

impl Nv12 {
    /// The luma plane, padding included.
    pub fn y_plane(&self) -> &[u8] {
        &self.data[..self.y_stride * self.height as usize]
    }

    /// The chroma plane, padding included.
    pub fn uv_plane(&self) -> &[u8] {
        &self.data[self.y_stride * self.height as usize..]
    }
}
