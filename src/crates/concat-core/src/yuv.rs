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
    /// Checks dimensions, row strides, and backing storage before a consumer
    /// indexes either plane. The data buffer may have trailing bytes, but it
    /// must contain every visible row including row padding.
    pub fn validate_layout(&self) -> Result<(), &'static str> {
        let width = usize::try_from(self.width).map_err(|_| "NV12 width is too large")?;
        let height = usize::try_from(self.height).map_err(|_| "NV12 height is too large")?;
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("NV12 dimensions must be non-zero and even");
        }
        if self.y_stride < width || self.uv_stride < width {
            return Err("NV12 row stride is smaller than the visible row");
        }
        let y_bytes = self.y_stride.checked_mul(height).ok_or("NV12 luma plane size overflow")?;
        let uv_bytes = self.uv_stride.checked_mul(height / 2).ok_or("NV12 chroma plane size overflow")?;
        let required = y_bytes.checked_add(uv_bytes).ok_or("NV12 buffer size overflow")?;
        if self.data.len() < required {
            return Err("NV12 buffer is shorter than its declared plane layout");
        }
        Ok(())
    }

    /// The luma plane, padding included. Validate the layout first when
    /// accepting an NV12 value from an untrusted or external producer.
    pub fn y_plane(&self) -> &[u8] {
        &self.data[..self.y_stride * self.height as usize]
    }

    /// The chroma plane, padding included. Validate the layout first when
    /// accepting an NV12 value from an untrusted or external producer.
    pub fn uv_plane(&self) -> &[u8] {
        &self.data[self.y_stride * self.height as usize..]
    }
}

#[cfg(test)]
mod tests {
    use super::{Nv12, YuvRange};

    fn frame(width: u32, height: u32, y_stride: usize, uv_stride: usize, len: usize) -> Nv12 {
        Nv12 {
            width,
            height,
            range: YuvRange::Limited,
            y_stride,
            uv_stride,
            data: vec![0; len],
        }
    }

    #[test]
    fn accepts_tightly_packed_and_padded_planes() {
        assert!(frame(4, 2, 4, 4, 12).validate_layout().is_ok());
        assert!(frame(4, 2, 8, 8, 24).validate_layout().is_ok());
    }

    #[test]
    fn rejects_zero_or_odd_dimensions() {
        assert!(frame(0, 2, 0, 0, 0).validate_layout().is_err());
        assert!(frame(3, 2, 3, 3, 9).validate_layout().is_err());
        assert!(frame(4, 3, 4, 4, 20).validate_layout().is_err());
    }

    #[test]
    fn rejects_short_strides_and_backing_storage() {
        assert!(frame(4, 2, 3, 4, 10).validate_layout().is_err());
        assert!(frame(4, 2, 4, 3, 10).validate_layout().is_err());
        assert!(frame(4, 2, 4, 4, 11).validate_layout().is_err());
    }

    #[test]
    fn rejects_overflowing_plane_sizes() {
        let value = frame(2, 2, usize::MAX, 2, 0);
        assert!(value.validate_layout().is_err());
    }
}
