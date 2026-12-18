// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Opt-in Android MediaCodec output to a caller-owned Surface.
//!
//! This source is deliberately separate from the CPU Decoder: it never
//! returns a CPU Frame and never enters libavfilter. Each opaque MediaCodec
//! frame is rendered to the supplied Surface and reduced to its generation
//! and presentation timestamp. The Kotlin ImageReader owner must acquire
//! the corresponding Image and retain it through GPU completion.
//!
//! This is the decoder-side P0 primitive, not a zero-copy compositor path.
//! AHardwareBuffer import, WGPU wrapping, and preview integration are later
//! stages.

use std::ffi::c_void;
use std::mem;
use std::path::{Path, PathBuf};

use concat_core::time::Rational;
use ffmpeg_the_third as ffmpeg;
use ffmpeg_the_third::codec::{self, decoder};
use ffmpeg_the_third::format::{self, Pixel};

use crate::error::{Error, Result};
use crate::feed;
use crate::ffi;
use crate::hardware;

/// FFmpeg's opaque MediaCodec helper. Its layout belongs to FFmpeg.
#[repr(C)]
struct AVMediaCodecContext {
    _private: [u8; 0],
}

/// FFmpeg's opaque output-buffer token stored in AVFrame::data[3].
#[repr(C)]
struct AVMediaCodecBuffer {
    _private: [u8; 0],
}

// ffmpeg-sys-the-third does not bind mediacodec.h. These declarations mirror
// only the public FFmpeg 8.1 C ABI; no FFmpeg structure is copied or defined.
unsafe extern "C" {
    fn av_mediacodec_alloc_context() -> *mut AVMediaCodecContext;
    fn av_mediacodec_default_init(
        avctx: *mut ffmpeg::sys::AVCodecContext,
        ctx: *mut AVMediaCodecContext,
        surface: *mut c_void,
    ) -> i32;
    fn av_mediacodec_default_free(avctx: *mut ffmpeg::sys::AVCodecContext);
    fn av_mediacodec_release_buffer(buffer: *mut AVMediaCodecBuffer, render: i32) -> i32;
}

/// A rendered Surface output, not a CPU pixel frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceFrameInfo {
    /// Decoder generation that produced this output. Seek advances it.
    pub generation: u64,
    /// Presentation timestamp relative to the stream's first timestamp,
    /// for editor timeline scheduling.
    pub timestamp: Option<Rational>,
    /// Original decoded PTS in the stream clock, before subtracting the
    /// container origin. This is the timestamp submitted to MediaCodec's
    /// output Surface and is the value to correlate with Image.timestamp.
    /// Keep it separate from `timestamp`: a non-zero container origin must
    /// not shift the producer timestamp used for ImageReader matching.
    pub surface_timestamp: Option<Rational>,
}

/// Owns the FFmpeg codec context whose MediaCodec helper was initialized.
struct SurfaceCodecContext {
    raw: *mut ffmpeg::sys::AVCodecContext,
}

impl Drop for SurfaceCodecContext {
    fn drop(&mut self) {
        // SAFETY: this context was successfully initialized. The decoder
        // wrapper is dropped before this owner and Context::wrap(Some(()))
        // does not free raw. FFmpeg 8.1 has no public avcodec_close API:
        // avcodec_free_context performs the internal codec close. Release
        // the helper's Surface global reference while AVCodecContext is
        // alive, then let avcodec_free_context close the decoder and free it.
        unsafe {
            av_mediacodec_default_free(self.raw);
            ffmpeg::sys::avcodec_free_context(&mut self.raw);
        }
    }
}

/// The decoder wrapper is intentionally declared before its raw owner.
/// Rust drops fields in declaration order, so the wrapper goes away before
/// the owner frees the helper and AVCodecContext.
struct SurfaceCodec {
    decoder: decoder::Video,
    _owner: SurfaceCodecContext,
}

/// An opt-in MediaCodec decoder that renders each output to a Surface.
///
/// The Surface remains owned by the caller and must outlive this decoder.
/// open takes a JNI reference valid for the duration of the call; FFmpeg
/// creates its own global reference after successful initialization.
pub struct SurfaceDecoder {
    path: PathBuf,
    input: format::context::Input,
    stream: usize,
    time_base: ffmpeg::Rational,
    start: Rational,
    codec: SurfaceCodec,
    held: feed::Held<ffmpeg::Packet>,
    generation: u64,
}

impl SurfaceDecoder {
    /// Opens the video stream and binds MediaCodec output to surface.
    ///
    /// # Safety
    ///
    /// surface must be a valid Android android/view/Surface JNI reference
    /// on the calling thread. It must remain valid for this call; FFmpeg
    /// retains its own global reference after successful initialization.
    pub unsafe fn open(path: impl AsRef<Path>, surface: *mut c_void) -> Result<Self> {
        ffi::init();
        if surface.is_null() {
            return Err(Error::Ffi {
                operation: "open MediaCodec Surface",
                path: path.as_ref().to_path_buf(),
                detail: "the Surface JNI reference is null".to_owned(),
            });
        }

        let drawn = crate::svg::readable(path.as_ref())?;
        let path = drawn.as_path();
        let input =
            ffmpeg::format::input(path).map_err(|error| ffi::fail("open", path, error))?;
        let stream = crate::probe::picture_stream(&input).ok_or_else(|| {
            Error::NoVideoStream {
                path: path.to_path_buf(),
            }
        })?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        let start = ffi::origin(&input);

        let parameters = stream.parameters();
        // SAFETY: the live video stream owns these codec parameters; format
        // is an AVPixelFormat integer in AVCodecParameters.
        let raw_format = unsafe { (*parameters.as_ptr()).format };
        let name = hardware::mediacodec_decoder(
            parameters.id(),
            Pixel::from(ffmpeg::sys::AVPixelFormat(raw_format)),
        )
        .ok_or_else(|| Error::Missing {
            what: "MediaCodec decoder",
            name: format!("{:?}", parameters.id()),
        })?;

        let codec = unsafe { SurfaceCodec::open(path, &stream, name, surface) }?;

        Ok(Self {
            path: path.to_path_buf(),
            input,
            stream: stream_index,
            time_base,
            start,
            codec,
            held: None,
            generation: 0,
        })
    }

    /// Reads, decodes, and renders the next output to the Surface.
    ///
    /// The returned timestamp identifies the rendered output. The matching
    /// ImageReader callback is asynchronous and must be paired by timestamp
    /// and generation by the caller.
    pub fn next_frame(&mut self) -> Result<Option<SurfaceFrameInfo>> {
        let stream = self.stream;
        let path = self.path.clone();
        let time_base = self.time_base;
        let start = self.start;
        let (decoder, held, input) = (
            &mut self.codec.decoder,
            &mut self.held,
            &mut self.input,
        );
        let decoded = feed::next_frame(decoder, held, || feed::read_packet(input, stream))
            .map_err(|stall| feed::fail(stall, &path))?;
        let Some(frame) = decoded else {
            return Ok(None);
        };

        if frame.format() != Pixel::MEDIACODEC {
            return Err(Error::Ffi {
                operation: "receive MediaCodec output",
                path,
                detail: format!(
                    "the named decoder returned {:?}, not an opaque MediaCodec frame",
                    frame.format()
                ),
            });
        }

        // Keep the PTS in both clocks. ImageReader reports the producer's
        // Surface timestamp, which corresponds to the original stream PTS;
        // editor scheduling uses the same PTS relative to the container
        // origin. Collapsing these into one value breaks matching whenever
        // the input has a non-zero start timestamp.
        let surface_timestamp = frame
            .timestamp()
            .and_then(|ticks| ffi::seconds(ticks, time_base));
        let timestamp = surface_timestamp.map(|timestamp| timestamp - start);

        // FFmpeg's MediaCodec decoder stores its opaque output-buffer token
        // in data[3]. It is not pixel memory and must never be copied.
        // SAFETY: this frame came from the MediaCodec decoder and remains
        // alive until after av_mediacodec_release_buffer returns.
        let token = unsafe { (*frame.as_ptr()).data[3].cast::<AVMediaCodecBuffer>() };
        if token.is_null() {
            return Err(Error::Ffi {
                operation: "render MediaCodec output",
                path,
                detail: "the opaque output-buffer token is null".to_owned(),
            });
        }

        // SAFETY: token belongs to this live MediaCodec frame and has not
        // been released before. This call consumes it exactly once.
        let released = unsafe { av_mediacodec_release_buffer(token, 1) };
        if released < 0 {
            return Err(ffi::fail(
                "render MediaCodec output",
                &path,
                ffmpeg::Error::from(released),
            ));
        }

        Ok(Some(SurfaceFrameInfo {
            generation: self.generation,
            timestamp,
            surface_timestamp,
        }))
    }

    /// Seeks in the stream clock and invalidates all earlier output callbacks.
    ///
    /// The generation advances before flushing/seeking, so an ImageReader
    /// callback racing with a failed seek is still rejected as stale.
    pub fn seek(&mut self, to: Rational) -> Result<()> {
        let next_generation = self.generation.checked_add(1).ok_or_else(|| Error::Ffi {
            operation: "advance Surface decoder generation",
            path: self.path.clone(),
            detail: "generation counter exhausted".to_owned(),
        })?;

        self.generation = next_generation;
        self.codec.decoder.flush();
        self.held = None;

        let target = ffi::av_ticks(to + self.start);
        self.input
            .seek(target, ..=target)
            .map_err(|error| ffi::fail("seek Surface decoder", &self.path, error))
    }

    /// Current generation, used to reject late ImageReader callbacks.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Width of the coded stream, for sizing the caller's ImageReader.
    pub fn width(&self) -> u32 {
        self.codec.decoder.width()
    }

    /// Height of the coded stream, for sizing the caller's ImageReader.
    pub fn height(&self) -> u32 {
        self.codec.decoder.height()
    }
}

impl SurfaceCodec {
    /// Builds the helper before opening the named MediaCodec decoder.
    ///
    /// # Safety
    ///
    /// surface must be a valid JNI reference as documented by
    /// SurfaceDecoder::open.
    unsafe fn open(
        path: &Path,
        stream: &ffmpeg::format::stream::Stream<'_>,
        name: &'static str,
        surface: *mut c_void,
    ) -> Result<Self> {
        let found = decoder::find_by_name(name).ok_or_else(|| Error::Missing {
            what: "decoder",
            name: name.to_owned(),
        })?;
        let mut context = codec::Context::from_parameters(stream.parameters())
            .map_err(|error| ffi::fail("codec parameters", path, error))?;

        // MediaCodec uses microseconds internally; the stream time base is
        // required for exact packet and output timestamp conversion.
        // SAFETY: the codec context is not opened yet; pkt_timebase is a
        // plain AVRational field.
        unsafe {
            (*context.as_mut_ptr()).pkt_timebase = stream.time_base().into();
        }

        // Allocate separately: default_init attaches this helper to
        // AVCodecContext only after it has created the Surface global ref.
        // A failed init therefore leaves this allocation unattached.
        let helper = unsafe { av_mediacodec_alloc_context() };
        if helper.is_null() {
            return Err(Error::Ffi {
                operation: "allocate MediaCodec context",
                path: path.to_path_buf(),
                detail: "av_mediacodec_alloc_context returned null".to_owned(),
            });
        }

        let raw = unsafe { context.as_mut_ptr() };
        // SAFETY: raw is a live, unopened AVCodecContext; helper is the
        // allocation above; surface is the caller's valid JNI reference.
        let initialized = unsafe { av_mediacodec_default_init(raw, helper, surface) };
        if initialized < 0 {
            // FFmpeg 8.1 does not attach helper to hwaccel_context when
            // initialization fails, so default_free cannot own this memory.
            // SAFETY: helper is still the unattached av_mallocz allocation.
            unsafe { ffmpeg::sys::av_free(helper.cast()) };
            return Err(ffi::fail(
                "initialize MediaCodec Surface",
                path,
                ffmpeg::Error::from(initialized),
            ));
        }

        // Transfer raw-context ownership to a guard before opening the
        // decoder. If avcodec_open2 fails, the guard still frees helper
        // first and the codec context second.
        mem::forget(context);
        let owner = SurfaceCodecContext { raw };
        // SAFETY: owner now exclusively frees raw. Some(()) disables the
        // wrapper's automatic avcodec_free_context to prevent double-free.
        let borrowed = unsafe { codec::Context::wrap(raw, Some(())) };
        let opened = borrowed
            .decoder()
            .open_as(found)
            .and_then(|opened| opened.video())
            .map_err(|error| ffi::fail("open MediaCodec decoder", path, error))?;

        Ok(Self {
            decoder: opened,
            _owner: owner,
        })
    }
}
