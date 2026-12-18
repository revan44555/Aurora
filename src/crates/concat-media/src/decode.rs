// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Pulling RGBA frames out of a file.
//!
//! One decoder does everything: it seeks to a start point and discards up to it frame-accurately,
//! turns the picture the way its rotation asks, scales, runs the clip's
//! effect chain through libavfilter, paces frames to a requested output rate
//! by duplicating and dropping, repeats a still forever, and stops after a
//! frame budget. Every frame comes with its real presentation timestamp.
//!
//! The codec runs on the platform's video hardware when the reader's
//! [`crate::hardware::HwPolicy`] and the process-wide preference say so, and on the CPU
//! otherwise; see [`crate::hardware`]. A frame decoded on the device is
//! copied back before the filtergraph sees it, so everything from there on
//! is the same path, and a device that fails at any point hands the reader
//! to software from the frame it was at. The frames that come out are the
//! same either way, in count, size and timing; only the pixels may differ
//! by the rounding of a different colour conversion.
//!
//! ## On the unsafe in here
//!
//! The wrapper crate owns every pointer, and the one raw write here is the
//! threading setting the wrapper has no accessor for. What this module
//! owns is the order things happen in.

#[cfg(target_os = "android")]
pub mod surface;

mod options;
pub use options::{ColorRange, ColorSignal, DecodeOptions};

use std::path::{Path, PathBuf};

use concat_core::frame::{Frame, Signal};
use concat_core::time::{FrameRate, Rational};
use ffmpeg_the_third as ffmpeg;
use ffmpeg_the_third::codec::decoder;
use ffmpeg_the_third::filter;
use ffmpeg_the_third::format::{self, Pixel};
use ffmpeg_the_third::util::frame::video::Video;

use crate::error::{Error, Result};
use crate::feed;
use crate::ffi;
use crate::hardware::{self, Device, HwDevice, Seat};

/// How [`Decoder::open_codec`] opens the codec.
enum Codec<'a> {
    /// libavcodec's own decoder for the stream, on the CPU.
    Software,
    /// libavcodec's own decoder, with this hwaccel device attached.
    On(&'a Device),
    /// A decoder by name in place of the built-in one: the platform's
    /// decoder wrapped as a codec, MediaCodec's.
    Named(&'static str),
}

/// Where a reader's codec runs when it is not plain software.
enum OnChip {
    /// A hwaccel: frames arrive in the device's memory, in this format,
    /// and are copied back.
    Accel(HwDevice, Pixel),
    /// The platform's own decoder behind a codec of its own: frames arrive
    /// in memory already. Holds its seat on the chip for as long as it
    /// lasts; see [`hardware::MEDIACODEC_READERS`].
    Wrapped { device: HwDevice, _seat: Seat },
}

impl OnChip {
    fn device(&self) -> HwDevice {
        match self {
            OnChip::Accel(device, _) | OnChip::Wrapped { device, .. } => *device,
        }
    }
}

/// Anything that yields frames in order.
///
/// The engine is written against this rather than against [`Decoder`], so
/// that a GPU-decode backend can be dropped in later, and so that tests can
/// feed synthetic frames without touching the disk.
pub trait FrameSource {
    /// Width of the frames this source produces.
    fn width(&self) -> u32;

    /// Height of the frames this source produces.
    fn height(&self) -> u32;

    /// The next frame, or `Ok(None)` at the end of the stream.
    fn next_frame(&mut self) -> Result<Option<Frame>>;

    /// When the frame just returned is meant to be shown, in the media's
    /// own clock. `None` when the container did not say.
    fn position(&self) -> Option<Rational> {
        None
    }
}

/// A source that can jump to an arbitrary point.
pub trait SeekableSource: FrameSource {
    /// Moves to `to`, or the nearest decodable point before it.
    ///
    /// The next [`FrameSource::next_frame`] returns the first frame at or
    /// after that point.
    fn seek(&mut self, to: Rational) -> Result<()>;
}

/// The signal a deep frame is decoded in, when `options` asks for one and
/// the source is one the compositor converts: nothing in the decoder's
/// graph may need eight bits, so no chain and no pre-chain.
fn deep_output(options: &DecodeOptions, color: Option<&ColorSignal>) -> Option<Signal> {
    if !options.deep || options.filter_chain.is_some() || options.pre_chain.is_some() {
        return None;
    }
    color?.deep_signal()
}

/// The filtergraph between the decoder and the caller, as one string.
///
/// Rotation first, so everything downstream sees the picture the way a
/// player would; then scale-to-fit, which is also where a wide or HDR
/// picture is brought into BT.709; then the effect chain at output
/// resolution (cheaper than filtering the source size, and parameters mean
/// the same thing at every export size); then the guard scale that pins the
/// frame size the caller was promised; then RGBA.
fn video_filter(
    rotation: i64,
    options: &DecodeOptions,
    width: u32,
    height: u32,
    color: Option<&ColorSignal>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(turn) = ffi::rotation_filters(rotation) {
        parts.push(turn.to_owned());
    }
    if let Some(pre) = &options.pre_chain {
        parts.push(pre.clone());
    }
    // A wide or HDR picture is converted whole, its range among the terms.
    // A BT.709 one is left to swscale's reading of the frames' own tag,
    // unless the caller has said what the levels really are: then the
    // range is named and the tag ignored, which is the whole of the fix
    // for a file that lies about it. A range read off the codec in place
    // of a tag is named only when it is full: the frames carry no tag for
    // swscale to read, and untagged already means limited to it.
    let deep = deep_output(options, color);
    let convert = match (color, options.color_range) {
        (Some(signal), _) if deep.is_some() => signal.native_args(),
        (Some(signal), _) if signal.is_wide() => signal.bt709_args(),
        (_, Some(range)) => format!(":in_range={}", range.scale_name()),
        (Some(signal), None) if signal.implied && signal.range == ffmpeg::color::Range::JPEG => {
            ":in_range=pc".to_owned()
        }
        _ => String::new(),
    };
    parts.push(format!("scale={width}:{height}:flags=bilinear{convert}"));
    if let Some(chain) = &options.filter_chain {
        parts.push(chain.clone());
        parts.push(format!("scale={width}:{height}:flags=bilinear"));
    }
    parts.push(
        if deep.is_some() {
            "format=rgba64le"
        } else {
            "format=rgba"
        }
        .to_owned(),
    );
    parts.join(",")
}

/// The libvpx decoder that reads this stream's WebM alpha layer, when it
/// has one the built-in decoder would drop.
///
/// A WebM track keeps its alpha in a second plane and marks itself
/// `alpha_mode=1`; libavcodec's own VP8 and VP9 decoders decode only the
/// colour plane, and a hardware decoder drops the layer too, so the picture
/// arrives opaque. libvpx reads both planes. See
/// <https://github.com/jub0t/Concat/issues/429>.
fn alpha_decoder(stream: &ffmpeg::format::stream::Stream<'_>) -> Option<&'static str> {
    let alpha = stream
        .metadata()
        .get("alpha_mode")
        .is_some_and(|mode| mode.trim() == "1");
    if !alpha {
        return None;
    }
    match stream.parameters().id() {
        ffmpeg::codec::Id::VP8 => Some("libvpx"),
        ffmpeg::codec::Id::VP9 => Some("libvpx-vp9"),
        _ => None,
    }
}

/// Where a container seek was asked to land, until the first picture after
/// it shows whether it did.
#[derive(Clone, Copy, Debug)]
struct Landing {
    /// The instant the caller wants, measured from the stream's first frame.
    target: Rational,
    /// The instant the container was last asked for: the target itself, or
    /// a point before it once the container has overshot.
    asked: Rational,
}

/// One decoded picture, before the filtergraph.
struct Source {
    frame: Video,
    pts: Option<Rational>,
}

/// Decodes a file through libavcodec and libavfilter.
pub struct Decoder {
    path: PathBuf,
    input: format::context::Input,
    stream: usize,
    time_base: ffmpeg::Rational,
    /// Where the file's timestamps start; every timestamp read has this
    /// taken off and every seek has it put back, so the file reads from
    /// its own first frame, in step with its sound. See `ffi::origin`.
    start: Rational,
    decoder: decoder::Video,
    rotation: i64,
    options: DecodeOptions,
    width: u32,
    height: u32,
    /// Built on the first frame, once its format and size are known;
    /// rebuilt if a later frame differs.
    graph: Option<(Pixel, u32, u32, filter::Graph)>,
    /// Frames before this instant are decoded and discarded - the exact
    /// half of a seek, after the container landed on a keyframe.
    discard_before: Option<Rational>,
    /// Frames at or before this instant are discarded too: where a reader
    /// that moved to software mid-file picks up, after the frame the
    /// device last gave it.
    discard_through: Option<Rational>,
    /// The seek whose landing is still to be checked; see
    /// [`Decoder::retreat`].
    landing: Option<Landing>,
    /// The last picture short of a seek's target, kept back in case none
    /// lands on the target itself; see [`Decoder::next_source`].
    short: Option<Video>,
    /// A picture already out of the codec, to be handed on next: the one
    /// past the target that sent the kept-back picture out first.
    stashed: Option<Video>,
    /// Where the codec runs when it is not on the CPU, or `None` in
    /// software, which is also where a failed device ends.
    hardware: Option<OnChip>,
    /// A packet the codec refused while full, to send again; see
    /// [`crate::feed`].
    held: feed::Held<ffmpeg::Packet>,
    /// Whether the codec has been handed anything since it opened or was
    /// last flushed. A codec with nothing in it is not flushed: MediaCodec
    /// flushed before its first output has lost the stream's parameter
    /// sets and must be handed them again, which a seek straight after
    /// opening - every reader opened at a start point - would do.
    fed: bool,
    /// The last picture's timestamp, for picking up in software after it.
    last_pts: Option<Rational>,
    /// The output frame instant the pacer is at, when pacing.
    tick: u64,
    origin: Rational,
    /// The source frame the pacer is showing, and the one after it.
    current: Option<Source>,
    pending: Option<Source>,
    source_done: bool,
    produced: u64,
    position: Option<Rational>,
    /// What the stream says its colour is.
    color: ColorSignal,
}

impl Decoder {
    /// Opens `path` for decoding.
    pub fn open(path: impl AsRef<Path>, options: &DecodeOptions) -> Result<Self> {
        ffi::init();
        // No slot rule on the chain, unlike the audio mix's: this graph is
        // the clip's own, in to out, and a chain that branches and rejoins
        // with labels - a bloom is a split, a blur and a screen blend - is
        // the shape half the catalogue's effects take. Held to the mix's
        // rule, every one of them failed to open on the CPU renderer. A
        // chain that is not a graph fails at the parse, with its error.

        // An SVG is read as its drawing, which FFmpeg can open; see svg.rs.
        let drawn = crate::svg::readable(path.as_ref())?;
        let path = drawn.as_path();
        let input = ffmpeg::format::input(path).map_err(|error| ffi::fail("open", path, error))?;
        let stream =
            crate::probe::picture_stream(&input).ok_or_else(|| Error::NoVideoStream {
                path: path.to_path_buf(),
            })?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        let start = ffi::origin(&input);
        let rotation = ffi::rotation(&stream);
        // Wide pixels are shown square: see `ffi::sample_aspect`.
        let aspect = ffi::sample_aspect(&stream);
        let coded = {
            let parameters = stream.parameters();
            (parameters.width(), parameters.height())
        };

        // The device the policy asks for this stream, if the process has
        // one; see `hardware::hardware_wins` for which streams it wants. A
        // codec that will not open on it opens in software instead, and the
        // reader is none the wiser past a line in the log.
        let (codec, format) = {
            let parameters = stream.parameters();
            // SAFETY: a live stream's codec parameters; for a video stream
            // `format` holds an AVPixelFormat.
            let raw = unsafe { (*parameters.as_ptr()).format };
            (
                parameters.id(),
                Pixel::from(ffmpeg::sys::AVPixelFormat(raw)),
            )
        };
        let software = || Self::open_codec(path, &stream, options, Codec::Software);
        // A WebM alpha layer is a plane the built-in VP8 and VP9 decoders
        // do not read, and no hwaccel hands it back either: the picture
        // would arrive opaque and cover the lanes below. libvpx reads it,
        // in software, so a track that says it has one goes there and to
        // no device.
        // https://github.com/jub0t/Concat/issues/429
        let (decoder, accelerated) = match (
            alpha_decoder(&stream),
            options.hardware.device_for(codec, format),
        ) {
            (Some(name), _) => match Self::open_codec(path, &stream, options, Codec::Named(name)) {
                Ok((decoder, _)) => (decoder, None),
                Err(error) => {
                    // A build without libvpx still plays the picture, with
                    // the alpha layer dropped rather than the file refused.
                    log::warn!("{name} does not open here: {error}");
                    software()?
                }
            },
            // MediaCodec: its own decoder, by name, when a seat is free.
            // Not for a keyframes-only reader: the wrapper ignores
            // `skip_frame`, so a filmstrip tile would decode its whole
            // group of pictures instead of one frame, and its pipeline
            // holds the first picture back until several packets are in -
            // a one-frame grab is the chip's worst case and the CPU's best.
            (None, Some(device @ HwDevice::MediaCodec)) => {
                // Nor for a reader drawing a small picture - a thumbnail, a
                // scrub copy being written - which the CPU makes in no time:
                // on the chip it held a seat the picture a person watches
                // needed, and the preview decoded on the CPU.
                let small = options.size.is_some_and(|(width, height)| {
                    u64::from(width) * u64::from(height) < hardware::MEDIACODEC_SMALLEST
                });
                let wrapped = hardware::mediacodec_decoder(codec, format)
                    .filter(|_| !options.keyframes_only && !small)
                    .filter(|&name| {
                        hardware::mediacodec_works(name, || {
                            first_picture_within(path, name, hardware::MEDIACODEC_FIRST_PICTURE)
                        })
                    })
                    .and_then(|name| hardware::mediacodec_seat().map(|seat| (name, seat)));
                match wrapped {
                    Some((name, seat)) => {
                        match Self::open_codec(path, &stream, options, Codec::Named(name)) {
                            Ok((decoder, _)) => {
                                hardware::note_wrapped(device, name);
                                (
                                    decoder,
                                    Some(OnChip::Wrapped {
                                        device,
                                        _seat: seat,
                                    }),
                                )
                            }
                            Err(error) => {
                                // Most often the phone's sessions are all
                                // taken, by this app or another.
                                hardware::note_fallback(
                                    device,
                                    "open the decoder",
                                    &error.to_string(),
                                );
                                software()?
                            }
                        }
                    }
                    None => software()?,
                }
            }
            (None, Some(device)) => match hardware::device(device) {
                Some(device) => {
                    match Self::open_codec(path, &stream, options, Codec::On(&device)) {
                        Ok(opened) => opened,
                        Err(error) => {
                            hardware::note_fallback(
                                device.kind(),
                                "open the decoder",
                                &error.to_string(),
                            );
                            software()?
                        }
                    }
                }
                None => software()?,
            },
            (None, None) => software()?,
        };
        // The caller's word over the file's, where the caller has one: the
        // file's tag is what the override exists to correct. Where neither
        // says, the codec's convention does; see `ColorRange::implied`.
        // Read off the stream, not the opened codec: MediaCodec's wrapper
        // writes the chip's own idea of the colour into the codec as it
        // starts - limited range on a stream that says nothing, NV12 for
        // the pixels - which is not what the file says.
        // SAFETY: a live stream's codec parameters; plain enum fields.
        let (tagged, primaries, transfer, matrix) = unsafe {
            let raw = stream.parameters().as_ptr();
            (
                ffmpeg::color::Range::from((*raw).color_range),
                ffmpeg::color::Primaries::from((*raw).color_primaries),
                ffmpeg::color::TransferCharacteristic::from((*raw).color_trc),
                ffmpeg::color::Space::from((*raw).color_space),
            )
        };
        let implied = options.color_range.is_none() && tagged == ffmpeg::color::Range::Unspecified;
        let color = ColorSignal {
            primaries,
            transfer,
            matrix,
            range: match options.color_range {
                Some(range) => range.as_ffmpeg(),
                None if implied => ColorRange::implied(codec, format).as_ffmpeg(),
                None => tagged,
            },
            implied,
        };

        let (width, height) = match options.size {
            Some(size) => size,
            None => ffi::displayed(coded.0, coded.1, aspect, rotation),
        };
        if width == 0 || height == 0 {
            return Err(Error::Probe {
                path: path.to_path_buf(),
                detail: "video stream has no usable size".to_owned(),
            });
        }

        let mut this = Self {
            path: path.to_path_buf(),
            input,
            stream: stream_index,
            time_base,
            start,
            decoder,
            rotation,
            options: options.clone(),
            width,
            height,
            graph: None,
            discard_before: None,
            discard_through: None,
            landing: None,
            short: None,
            stashed: None,
            hardware: accelerated,
            held: None,
            fed: false,
            last_pts: None,
            tick: 0,
            origin: Rational::ZERO,
            current: None,
            pending: None,
            source_done: false,
            produced: 0,
            position: None,
            color,
        };
        if let Some(start) = options.start
            && !start.is_zero()
        {
            this.jump(start)?;
        }
        Ok(this)
    }

    /// Opens the stream's codec as `codec` says. Gives back the opened
    /// decoder and, when it is on a hwaccel device, where.
    fn open_codec(
        path: &Path,
        stream: &ffmpeg::format::stream::Stream<'_>,
        options: &DecodeOptions,
        codec: Codec<'_>,
    ) -> Result<(decoder::Video, Option<OnChip>)> {
        let mut context = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .map_err(|error| ffi::fail("codec parameters", path, error))?;
        // Every core. libavcodec's API opens a decoder on one thread unless
        // told otherwise (the `ffmpeg` tool turns threads on for itself), and
        // a seek decodes every frame from the keyframe before it: on one
        // thread a 4K H.264 file decoded at about 87 frames a second, and a
        // scrub waited 400 ms for its frame. Frame threads for that walk,
        // slice threads for files cut into slices; zero lets the codec
        // count, and a caller working in the background says how many.
        // SAFETY: the context is not opened yet, which is when threading is
        // set, and both fields are plain integers.
        unsafe {
            let raw = context.as_mut_ptr();
            (*raw).thread_type = ffmpeg::sys::FF_THREAD_FRAME | ffmpeg::sys::FF_THREAD_SLICE;
            (*raw).thread_count = i32::from(options.threads);
        }
        let (accelerated, named) = match codec {
            Codec::Software => (None, None),
            Codec::On(device) => (
                device
                    .attach(&mut context)
                    .map(|format| OnChip::Accel(device.kind(), format)),
                None,
            ),
            Codec::Named(name) => {
                let found = decoder::find_by_name(name).ok_or_else(|| Error::Missing {
                    what: "decoder",
                    name: name.to_owned(),
                })?;
                // MediaCodec counts time in microseconds; told the stream's
                // clock, the wrapper converts each packet's timestamp there
                // and every frame's back, exactly for any clock coarser than
                // a microsecond, which is every one a container uses.
                // SAFETY: the context is not opened yet; a plain rational.
                unsafe {
                    (*context.as_mut_ptr()).pkt_timebase = stream.time_base().into();
                }
                (None, Some(found))
            }
        };
        let opened = match named {
            Some(found) => context
                .decoder()
                .open_as(found)
                .and_then(|opened| opened.video()),
            None => context.decoder().video(),
        };
        let mut decoder = opened.map_err(|error| ffi::fail("open decoder", path, error))?;
        if options.keyframes_only {
            decoder.skip_frame(ffmpeg::Discard::NonKey);
        }
        Ok((decoder, accelerated))
    }

    /// How many frames have been produced so far.
    pub const fn produced(&self) -> u64 {
        self.produced
    }

    /// The device the codec is decoding on, or `None` in software: also
    /// the answer once a device has failed and the reader has moved on
    /// without it, or once the codec has shown, with its first frame, that
    /// it declined the device for this stream.
    pub fn hardware(&self) -> Option<HwDevice> {
        self.hardware.as_ref().map(OnChip::device)
    }

    /// Reopens the codec in software and carries on from `from`: the frame
    /// at that instant is the next one out, or the one after it with
    /// `after`. The pacer's state is kept, so what comes out is what would
    /// have come out of the device. `None` starts over from the origin,
    /// which is the best a stream with no timestamps allows.
    fn resume_in_software(&mut self, from: Option<Rational>, after: bool) -> Result<()> {
        let decoder = {
            let stream = self
                .input
                .stream(self.stream)
                .ok_or_else(|| Error::NoVideoStream {
                    path: self.path.clone(),
                })?;
            Self::open_codec(&self.path, &stream, &self.options, Codec::Software)?.0
        };
        let at = from.unwrap_or(self.origin);
        self.seek_to(at)?;
        self.decoder = decoder;
        // The old codec, and its seat on the chip, go now.
        self.hardware = None;
        self.held = None;
        self.fed = false;
        self.short = None;
        self.stashed = None;
        if !self.options.keyframes_only {
            if after {
                self.discard_through = Some(at);
            } else {
                self.discard_before = Some(self.discard_before.map_or(at, |before| before.max(at)));
            }
        }
        Ok(())
    }

    /// The container seek to `target`, in `AV_TIME_BASE` ticks: the keyframe
    /// at or before it, never one after, so the frames short of the target
    /// can be decoded and dropped. The MP4s VLC's stream output writes leave
    /// their first picture out of the keyframe table, and FFmpeg then finds
    /// no keyframe before any target short of the second one; those seeks
    /// go to 0 instead, which their edit list - the picture starts 14 ms
    /// in - still lets land on the first picture. Without it the monitor
    /// stayed black for those seconds and the media thumbnail never came.
    fn seek_input(&mut self, target: i64) -> Result<()> {
        self.input
            .seek(target, ..=target)
            .or_else(|error| {
                log::debug!(
                    "{}: no keyframe at or before {target}, reading from the top ({error})",
                    self.path.display()
                );
                self.input.seek(0, ..=0).map_err(|_| error)
            })
            .map_err(|error| ffi::fail("seek", &self.path, error))
    }

    /// Back to the first packet of the file.
    ///
    /// A stream whose clock may jump - MPEG-TS and MPEG-PS, which say so
    /// with `AVFMT_TS_DISCONT` - goes back by byte. Its first timestamp is
    /// 1.4 s or more in, and a seek to it by time is a search over the
    /// file's timestamps that, asked for the very first one (or for a
    /// microsecond short of it, which is where rounding `start` down to
    /// whole microseconds puts the request), finds nothing at or before it
    /// and leaves the demuxer at the end of the file: no picture at all.
    /// Everything else seeks by time to its own first timestamp.
    fn seek_top(&mut self) -> Result<()> {
        // SAFETY: the input is open for the decoder's lifetime, so its
        // format pointer is valid; `flags` is a plain integer.
        let by_byte = unsafe {
            let format = (*self.input.as_ptr()).iformat;
            !format.is_null() && {
                let flags = (*format).flags;
                flags & ffmpeg::sys::AVFMT_TS_DISCONT != 0
                    && flags & ffmpeg::sys::AVFMT_NO_BYTE_SEEK == 0
            }
        };
        if by_byte {
            // SAFETY: an open input; a byte seek to offset 0 of every
            // stream.
            let done = unsafe {
                ffmpeg::sys::av_seek_frame(
                    self.input.as_mut_ptr(),
                    -1,
                    0,
                    ffmpeg::sys::AVSEEK_FLAG_BYTE,
                )
            };
            if done >= 0 {
                return Ok(());
            }
        }
        self.seek_input(ffi::av_ticks(self.start))
    }

    /// The container seek to `at`, measured from the stream's first frame,
    /// with its landing left for the first picture after it to check. The
    /// start of the stream is the top of the file, which needs no check.
    fn seek_to(&mut self, at: Rational) -> Result<()> {
        if at <= Rational::ZERO {
            self.landing = None;
            return self.seek_top();
        }
        self.landing = Some(Landing {
            target: at,
            asked: at,
        });
        self.seek_input(ffi::av_ticks(at + self.start))
    }

    /// Seeks again, further back, after the container landed past the
    /// picture `landing` wanted - or past the end of the picture stream.
    ///
    /// A seek asks for the keyframe at or before the target, and MP4, MOV
    /// and Matroska keep an index that answers exactly. MPEG-TS and MPEG-PS
    /// keep none: libavformat searches the file's timestamps and lands a
    /// group of pictures late, on the next keyframe, or - with one keyframe
    /// every few seconds - at the end of the file. A camera's MTS showed
    /// the wrong moment, or no picture at all, wherever a scrub or a
    /// clip's in-point sought to, and an MPEG-2 .mpg started twelve frames
    /// in (#457). The first picture after a seek tells: one timestamped
    /// after the target means the picture on screen at the target was
    /// skipped. The retry asks for a point a second before the target, then
    /// four, then sixteen and so on, and for the top of the file once that
    /// passes the start, which always lands; the frames short of the target
    /// are decoded and dropped as after any seek.
    fn retreat(&mut self, landing: Landing) -> Result<()> {
        let short = landing.target - landing.asked;
        let step = if short.is_zero() {
            Rational::from_int(1)
        } else {
            short * Rational::from_int(4)
        };
        let back = landing.target - step;
        log::debug!(
            "{}: a seek for {:.3} s landed past it; seeking from {:.3} s",
            self.path.display(),
            landing.target.as_f64(),
            back.as_f64().max(0.0)
        );
        if back <= Rational::ZERO {
            self.landing = None;
            self.seek_top()?;
        } else {
            self.landing = Some(Landing {
                target: landing.target,
                asked: back,
            });
            self.seek_input(ffi::av_ticks(back + self.start))?;
        }
        if self.fed {
            self.decoder.flush();
            self.fed = false;
        }
        self.held = None;
        self.short = None;
        self.stashed = None;
        Ok(())
    }

    /// One tick of the stream's clock, and never more than a millisecond:
    /// how far past an instant a frame meant for it can be stamped by a
    /// container that rounds - Matroska, WebM, FLV and ASF to whole
    /// milliseconds - without being taken for the frame after it.
    fn slack(&self) -> Rational {
        ffi::seconds(1, self.time_base)
            .unwrap_or(Rational::ZERO)
            .min(Rational::new(1, 1000))
    }

    /// The container seek, and the state reset that goes with it.
    fn jump(&mut self, to: Rational) -> Result<()> {
        self.seek_to(to)?;
        // Every picture and packet the codec holds is from before the
        // seek: out, and so is the packet it refused. For MediaCodec this
        // is the codec's own flush, which it needs before a jump.
        if self.fed {
            self.decoder.flush();
            self.fed = false;
        }
        self.held = None;
        self.short = None;
        self.stashed = None;
        // Keyframes only: the picture the container landed on is the one
        // wanted, and discarding up to the target would throw it away and
        // wait for the *next* keyframe, a whole group of pictures late.
        self.discard_before = (!self.options.keyframes_only).then_some(to);
        self.discard_through = None;
        self.last_pts = None;
        self.origin = to;
        self.tick = 0;
        self.current = None;
        self.pending = None;
        self.source_done = false;
        self.position = None;
        Ok(())
    }

    /// The next picture out of the codec, or `None` at the end of the file.
    /// After a seek the first is the picture on screen at the target: the
    /// one stamped there, or the last one before it when none is - frames
    /// before that never come out of here. A frame from a hwaccel device is
    /// copied back to memory before it does.
    fn next_source(&mut self) -> Result<Option<Source>> {
        loop {
            // Packets for other streams are skipped; the end of the file
            // drains the codec so its last few frames come out at all; a
            // packet the codec refuses while full is kept and sent again.
            let decoded = match self.stashed.take() {
                Some(frame) => Ok(Some(frame)),
                None => {
                    self.fed = true;
                    let read = || feed::read_packet(&mut self.input, self.stream);
                    feed::next_frame(&mut self.decoder, &mut self.held, read)
                }
            };
            let mut frame = match decoded {
                Ok(Some(frame)) => frame,
                // Nothing at all after a seek: the container landed past
                // the end of the picture stream, not on the keyframe asked
                // for.
                Ok(None) => match (self.landing.take(), self.short.take()) {
                    (Some(landing), _) => {
                        self.retreat(landing)?;
                        continue;
                    }
                    // The picture ended short of the target: its last frame
                    // is the one on screen there.
                    (None, Some(short)) => {
                        self.discard_before = None;
                        short
                    }
                    (None, None) => return Ok(None),
                },
                Err(feed::Stall::Read(error)) => return Err(ffi::fail("read", &self.path, error)),
                Err(stall) if self.hardware.is_some() => {
                    // The device choked on a stream it had accepted.
                    // Software takes over after the last frame the reader
                    // was given.
                    let device = self.hardware.take().expect("checked").device();
                    let (stage, detail) = match &stall {
                        feed::Stall::Send(error) => ("take a packet", error.to_string()),
                        feed::Stall::Receive(error) => ("decode a frame", error.to_string()),
                        _ => ("keep decoding", "it stopped taking packets".to_owned()),
                    };
                    hardware::note_fallback(device, stage, &detail);
                    self.resume_in_software(self.last_pts, self.last_pts.is_some())?;
                    continue;
                }
                Err(stall) => return Err(feed::fail(stall, &self.path)),
            };
            let stamp = |frame: &Video| {
                frame
                    .timestamp()
                    .and_then(|ticks| ffi::seconds(ticks, self.time_base))
                    .map(|pts| pts - self.start)
            };
            let mut pts = stamp(&frame);
            // The first picture after a seek is the keyframe it landed on.
            // One later than the target - by more than a tick of the
            // stream's clock, which a container that rounds to milliseconds
            // can put a frame past its true instant, and never more than a
            // millisecond, which a clock as coarse as the frames would be -
            // means the picture on screen at the target was skipped.
            if let Some(landing) = self.landing.take()
                && pts.is_some_and(|pts| pts > landing.target + self.slack())
            {
                self.retreat(landing)?;
                continue;
            }
            // A frame short of a seek's target is let go before it is copied
            // off the chip: a seek decodes from the keyframe before it, up
            // to a second or more of frames, and a full-size copy back of
            // each one it throws away made every scrub on a Windows GPU
            // decoder wait for all of them (#472). The last of them is kept
            // back, uncopied: when the next frame is past the target, no
            // frame sits on it - a variable-rate recording that holds a
            // still screen for seconds, a phone clip whose frames drift off
            // the grid - and the picture on screen there is the one before.
            // Handing on the next instead showed, after any seek into such
            // a pause, the picture from after it, seconds early (#457).
            if let (Some(before), Some(at)) = (self.discard_before, pts) {
                if at < before {
                    self.short = Some(frame);
                    continue;
                }
                if at > before + self.slack()
                    && let Some(short) = self.short.take()
                {
                    self.stashed = Some(frame);
                    frame = short;
                    pts = stamp(&frame);
                }
                self.short = None;
            }
            if let (Some(through), Some(pts)) = (self.discard_through, pts)
                && pts <= through
            {
                continue;
            }
            if let Some(&OnChip::Accel(device, format)) = self.hardware.as_ref() {
                if frame.format() == format {
                    frame = match hardware::download(&frame) {
                        Ok(copy) => copy,
                        Err(error) => {
                            hardware::note_fallback(
                                device,
                                "copy a frame back",
                                &error.to_string(),
                            );
                            self.resume_in_software(pts, false)?;
                            continue;
                        }
                    };
                } else {
                    // The codec set the device up for this stream and the
                    // device said no, so the codec went on in software by
                    // itself; the frames are fine.
                    hardware::note_fallback(
                        device,
                        "take this stream",
                        "the codec decoded it in software",
                    );
                    self.hardware = None;
                }
            }
            // FFmpeg's ProRes decoder reads the picture's matrix into the
            // stream and leaves every frame it makes untagged, and swscale
            // then reads BT.601 into what is a BT.709 picture: a ProRes
            // 4444 overlay's reds came back orange. Its frames are given
            // the stream's matrix where they say none. Only ProRes: the
            // other decoders tag their frames as their streams are tagged.
            if self.decoder.id() == ffmpeg::codec::Id::PRORES
                && self.color.matrix != ffmpeg::color::Space::Unspecified
            {
                // SAFETY: a frame this reader owns; the matrix is a plain
                // field the filtergraph reads with the picture.
                unsafe {
                    let raw = frame.as_mut_ptr();
                    if (*raw).colorspace == ffmpeg::sys::AVColorSpace::UNSPECIFIED {
                        (*raw).colorspace = self.color.matrix.into();
                    }
                }
            }
            // MediaCodec tags its pictures with what the chip assumed, which
            // for a stream that says nothing is not what the scaler reads
            // from the stream for a software decoder's frames: a test
            // pattern's green came back 211 for 254, on the monitor and in
            // the export. Its frames are given the stream's own tags.
            if matches!(self.hardware, Some(OnChip::Wrapped { .. })) {
                frame.set_color_primaries(self.color.primaries);
                frame.set_color_transfer_characteristic(self.color.transfer);
                frame.set_color_space(self.color.matrix);
                frame.set_color_range(if self.color.implied {
                    ffmpeg::color::Range::Unspecified
                } else {
                    self.color.range
                });
            }
            self.discard_before = None;
            self.discard_through = None;
            self.last_pts = pts;
            return Ok(Some(Source { frame, pts }));
        }
    }

    /// Runs one decoded picture through the graph and copies the RGBA out.
    fn convert(&mut self, source: &Video) -> Result<Frame> {
        let key = (source.format(), source.width(), source.height());
        if self
            .graph
            .as_ref()
            .is_none_or(|(format, width, height, _)| (*format, *width, *height) != key)
        {
            let graph = self.build_graph(key.0, key.1, key.2)?;
            self.graph = Some((key.0, key.1, key.2, graph));
        }
        let (.., graph) = self.graph.as_mut().expect("just built");

        {
            let mut context = graph.get("in").expect("the graph has an input");
            context
                .source()
                .add(source)
                .map_err(|error| ffi::fail("filter", &self.path, error))?;
        }
        let mut filtered = Video::empty();
        {
            let mut context = graph.get("out").expect("the graph has an output");
            context
                .sink()
                .frame(&mut filtered)
                .map_err(|error| ffi::fail("filter output", &self.path, error))?;
        }

        // The sink's picture is RGBA already - sixteen bits a channel for a
        // deep frame - and only its row padding differs from the packed
        // buffer a Frame is.
        let deep = deep_output(&self.options, Some(&self.color));
        let width = filtered.width();
        let height = filtered.height();
        let row = width as usize * if deep.is_some() { 8 } else { 4 };
        let stride = filtered.stride(0);
        let data = filtered.data(0);
        let mut pixels = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            pixels.extend_from_slice(&data[y * stride..y * stride + row]);
        }
        let frame = match deep {
            Some(signal) => Frame::from_rgba64(width, height, pixels, signal),
            None => Frame::from_rgba(width, height, pixels),
        };
        frame.ok_or_else(|| Error::Probe {
            path: self.path.clone(),
            detail: "the filtergraph produced a frame of the wrong size".to_owned(),
        })
    }

    fn build_graph(&self, format: Pixel, width: u32, height: u32) -> Result<filter::Graph> {
        let mut graph = filter::Graph::new();
        let args = format!(
            "video_size={width}x{height}:pix_fmt={}:time_base={}/{}:pixel_aspect=1/1",
            Into::<ffmpeg::sys::AVPixelFormat>::into(format).0,
            self.time_base.numerator(),
            self.time_base.denominator()
        );
        let missing = |name: &str| Error::Missing {
            what: "filter",
            name: name.to_owned(),
        };
        graph
            .add(
                &filter::find("buffer").ok_or_else(|| missing("buffer"))?,
                "in",
                &args,
            )
            .map_err(|error| ffi::fail("buffer source", &self.path, error))?;
        graph
            .add(
                &filter::find("buffersink").ok_or_else(|| missing("buffersink"))?,
                "out",
                "",
            )
            .map_err(|error| ffi::fail("buffer sink", &self.path, error))?;
        let spec = video_filter(
            self.rotation,
            &self.options,
            self.width,
            self.height,
            Some(&self.color),
        );
        graph
            .output("in", 0)
            .and_then(|parser| parser.input("out", 0))
            .and_then(|parser| parser.parse(&spec))
            .map_err(|error| ffi::fail("filter graph", &self.path, error))?;
        graph
            .validate()
            .map_err(|error| ffi::fail("filter graph", &self.path, error))?;
        Ok(graph)
    }

    /// Without pacing: every source frame, in order.
    fn next_unpaced(&mut self) -> Result<Option<Frame>> {
        let Some(source) = self.next_source()? else {
            if self.options.looping
                && let Some(last) = self.current.as_ref()
            {
                self.position = last.pts;
                let frame = share(&last.frame);
                return Ok(Some(self.convert(&frame)?));
            }
            return Ok(None);
        };
        self.position = source.pts;
        // The buffer source takes the picture it is handed, and a repeating
        // decoder needs that picture again after the end: it converts a
        // reference and keeps the original, as the paced path does.
        let frame = if self.options.looping {
            let reference = share(&source.frame);
            self.convert(&reference)?
        } else {
            self.convert(&source.frame)?
        };
        self.current = Some(source);
        Ok(Some(frame))
    }

    /// With pacing: the source frame on screen at the next output instant.
    fn next_paced(&mut self, rate: FrameRate) -> Result<Option<Frame>> {
        let target = self.origin + rate.frame_duration() * Rational::from_int(self.tick as i64);

        // Advance until `pending` is the first frame after the target, so
        // `current` is the one on screen at it. A frame with no timestamp
        // counts as the next one in line. A frame within a tick of the
        // stream's clock past the target is the one meant for it: Matroska,
        // WebM, FLV and ASF stamp in whole milliseconds, so the 30 fps
        // frame due at 1.4667 s says 1.467, and taken at its word every
        // exported frame from MKV, WebM, FLV or WMV footage was the one
        // before the picture the preview showed (#457). Never more than a
        // quarter of an output frame, so a clock as coarse as the frames
        // themselves does not pull the next one in early.
        let tick = ffi::seconds(1, self.time_base).unwrap_or(Rational::ZERO);
        let due = target + tick.min(rate.frame_duration() / Rational::from_int(4));
        while !self.source_done
            && self
                .pending
                .as_ref()
                .is_none_or(|next| next.pts.is_none_or(|pts| pts <= due))
        {
            if let Some(next) = self.pending.take() {
                self.current = Some(next);
            }
            match self.next_source()? {
                Some(source) => self.pending = Some(source),
                None => self.source_done = true,
            }
        }
        if self.current.is_none() {
            // Nothing at or before the target: the first frame of the file
            // sits after it, and shows from the first instant, as it would
            // through any player.
            self.current = self.pending.take();
        }
        let Some(current) = self.current.as_ref() else {
            return Ok(None);
        };
        if self.source_done && self.pending.is_none() && !self.options.looping {
            // Past the last frame. It has already shown once at its own
            // instant; the file is over. Its stamp is read with the same
            // tick of slack as above: a last frame stamped late would
            // otherwise be held for one output frame more than it lasts.
            if let Some(pts) = current.pts
                && pts + rate.frame_duration() <= due
            {
                return Ok(None);
            }
        }
        self.position = Some(target);
        self.tick += 1;
        let frame = share(&current.frame);
        Ok(Some(self.convert(&frame)?))
    }
}

impl Decoder {
    /// What the stream says its colour is; see [`ColorSignal`].
    pub fn color(&self) -> ColorSignal {
        self.color
    }
}

impl FrameSource for Decoder {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn position(&self) -> Option<Rational> {
        self.position
    }

    fn next_frame(&mut self) -> Result<Option<Frame>> {
        if self
            .options
            .max_frames
            .is_some_and(|limit| self.produced >= limit)
        {
            return Ok(None);
        }
        let frame = match self.options.frame_rate {
            Some(rate) => self.next_paced(rate)?,
            None => self.next_unpaced()?,
        };
        if frame.is_some() {
            self.produced += 1;
        }
        Ok(frame)
    }
}

/// Whether MediaCodec's decoder `name` gives the first picture of
/// `path`'s video within `wait` - [`hardware::MEDIACODEC_FIRST_PICTURE`] for a
/// reader; see [`hardware::Verdicts`] for why a decoder is asked before it
/// is trusted.
///
/// The try runs on a thread of its own, with its own demuxer and codec,
/// because a decoder that wedges never returns control to the caller; a
/// wedged try is left behind on its thread, and the reader never waits on
/// it past the deadline. A try that answers late still has its say, for
/// the readers that come after.
fn first_picture_within(path: &Path, name: &'static str, wait: std::time::Duration) -> bool {
    let path = path.to_path_buf();
    let (answer, answered) = std::sync::mpsc::channel();
    let tried = std::thread::Builder::new()
        .name("mediacodec-first-picture".to_owned())
        .spawn(move || {
            let attempt = || -> Option<()> {
                let mut input = ffmpeg::format::input(&path).ok()?;
                let (mut codec, index) = {
                    let stream = crate::probe::picture_stream(&input)?;
                    let (codec, _) = Decoder::open_codec(
                        &path,
                        &stream,
                        &DecodeOptions::default(),
                        Codec::Named(name),
                    )
                    .ok()?;
                    (codec, stream.index())
                };
                let mut held = None;
                let read = || feed::read_packet(&mut input, index);
                feed::next_frame(&mut codec, &mut held, read)
                    .ok()?
                    .map(|_| ())
            };
            let works = attempt().is_some();
            let _ = answer.send(works);
            // Late or not, what it found is the verdict from now on: a
            // decoder that was only slow to start is not written off for
            // the life of the process.
            hardware::mediacodec_answered(name, works);
        });
    tried.is_ok() && answered.recv_timeout(wait).unwrap_or(false)
}

/// A second reference to `frame`'s picture: the same buffers, counted,
/// so a graph that takes the reference (`buffersrc` does) takes nothing
/// from the frame's owner. `Video::clone` copies the pixels - fifty
/// megabytes a frame at 8K - and the pacer clones a frame for every output
/// frame it repeats (audit 2026-09-23, #16). A frame with nothing to share
/// is copied the old way.
fn share(frame: &Video) -> Video {
    let mut shared = Video::empty();
    // SAFETY: both pointers are the wrappers' own valid AVFrames for the
    // duration of the call; av_frame_ref adds references to the source's
    // buffers and copies its properties into the empty destination, and
    // touches nothing else. On failure the destination is left unref'd.
    let result = unsafe { ffmpeg::sys::av_frame_ref(shared.as_mut_ptr(), frame.as_ptr()) };
    if result < 0 { frame.clone() } else { shared }
}

impl SeekableSource for Decoder {
    fn seek(&mut self, to: Rational) -> Result<()> {
        self.jump(to)
    }
}

#[cfg(test)]
mod tests;
