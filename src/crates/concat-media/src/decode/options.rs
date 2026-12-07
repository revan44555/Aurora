// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Decoder configuration and source colour interpretation.

use concat_core::frame::Signal;
use concat_core::time::{FrameRate, Rational};
use ffmpeg_the_third as ffmpeg;
use ffmpeg_the_third::format::Pixel;

use crate::hardware::{HwDevice, HwPolicy};

/// How to open a decoder.
#[derive(Clone, Debug, Default)]
pub struct DecodeOptions {
    /// Seek here before the first frame.
    pub start: Option<Rational>,
    /// Stop after this many frames.
    pub max_frames: Option<u64>,
    /// Scale to this size. Defaults to the file's own displayed dimensions.
    pub size: Option<(u32, u32)>,
    /// Pace output to this frame rate, duplicating or dropping source frames
    /// so that exactly one comes out per output frame instant.
    pub frame_rate: Option<FrameRate>,
    /// Repeat the last frame forever.
    ///
    /// A still image is a one-frame stream: decode it normally and you get a
    /// single frame and then end-of-stream, which on a timeline means the
    /// picture vanishes after 1/30th of a second. Looping makes it behave like
    /// footage of arbitrary length, and the caller stops pulling when the clip
    /// ends.
    pub looping: bool,
    /// Extra FFmpeg video filters, applied after any scaling. Empty for none.
    ///
    /// This is how video effects reach the pixels: the same "one FFmpeg
    /// string" design the audio filters use, so there is no second effect
    /// implementation to drift from. A final scale back to the requested
    /// size follows the chain, so an effect that changes the frame size
    /// cannot change what the caller receives.
    pub filter_chain: Option<String>,
    /// A filter chain applied *before* the fit scale, in the source's own
    /// pixels: where a crop lives, since a crop changes what the fit is of.
    pub pre_chain: Option<String>,
    /// Decode keyframes only, and let a seek land on the keyframe at or
    /// before its target rather than walking forward to the exact frame.
    ///
    /// For a thumbnail or a filmstrip tile, the exact frame is not worth
    /// what it costs: reaching it means decoding every frame from the
    /// keyframe before it at full resolution, up to a whole group of
    /// pictures - hundreds of frames on a screen recording - to keep one.
    /// With this set the codec skips everything that is not a keyframe and a
    /// seek returns the first picture it lands on, so a tile costs one
    /// decoded frame. Never for anything a person will watch or export: the
    /// frame is near the instant, not at it.
    pub keyframes_only: bool,
    /// Threads the codec may use, or zero to let it count the cores.
    ///
    /// Zero for anything a person is waiting on: a scrub wants its frame
    /// on every core. A few for a proxy being written in the background,
    /// where the whole point is that the machine stays usable meanwhile.
    pub threads: u16,
    /// Whether to decode on the platform's video hardware. The default
    /// follows the process-wide preference, [`crate::set_hardware_decode`],
    /// so the window's toggle reaches every reader without being passed
    /// through each one; a reader can insist on software or on a device.
    /// A device that fails is never an error: the reader carries on in
    /// software. See [`crate::hardware`].
    pub hardware: HwPolicy,
    /// What the picture's levels are taken to be, over whatever the file
    /// says: for a file tagged wrong, or tagged nothing and holding the
    /// other range, which is how a screen recording ends up grey where
    /// it should be black. `None` reads the file's tag and, where there
    /// is none, takes video range the way a player does. See
    /// [`ColorRange`].
    pub color_range: Option<ColorRange>,
    /// Keep a wide or HDR source's own signal, at sixteen bits a channel,
    /// rather than tone-map it to eight-bit Rec. 709 on the CPU: for a
    /// caller whose frames go straight to the GPU, which converts them as it
    /// uploads. Ignored for a narrow source, and where a chain or a
    /// pre-chain runs, since those are FFmpeg filters on eight bits. See
    /// [`concat_core::frame::Frame::signal`].
    pub deep: bool,
}

impl DecodeOptions {
    /// Seeks to `start` before decoding.
    pub fn starting_at(mut self, start: Rational) -> Self {
        self.start = Some(start);
        self
    }

    /// Stops after `count` frames.
    pub fn limited_to(mut self, count: u64) -> Self {
        self.max_frames = Some(count);
        self
    }

    /// Scales output to `width` by `height`.
    pub fn scaled_to(mut self, width: u32, height: u32) -> Self {
        self.size = Some((width, height));
        self
    }

    /// Paces output to `rate`.
    pub fn at_rate(mut self, rate: FrameRate) -> Self {
        self.frame_rate = Some(rate);
        self
    }

    /// Repeats the last frame forever. See [`DecodeOptions::looping`].
    pub fn repeating(mut self) -> Self {
        self.looping = true;
        self
    }

    /// Applies `chain` before the fit scale. See [`DecodeOptions::pre_chain`].
    pub fn prefiltered(mut self, chain: impl Into<String>) -> Self {
        let chain = chain.into();
        self.pre_chain = (!chain.is_empty()).then_some(chain);
        self
    }

    /// Applies `chain` after scaling. See [`DecodeOptions::filter_chain`].
    pub fn filtered(mut self, chain: impl Into<String>) -> Self {
        let chain = chain.into();
        self.filter_chain = (!chain.is_empty()).then_some(chain);
        self
    }

    /// Decodes keyframes only. See [`DecodeOptions::keyframes_only`].
    pub fn nearest_keyframes(mut self) -> Self {
        self.keyframes_only = true;
        self
    }

    /// Limits the codec to `threads`. See [`DecodeOptions::threads`].
    pub fn threaded(mut self, threads: u16) -> Self {
        self.threads = threads;
        self
    }

    /// Decodes on `device`, whatever the preference says, and in software
    /// if the device will not. See [`DecodeOptions::hardware`].
    pub fn accelerated(mut self, device: HwDevice) -> Self {
        self.hardware = HwPolicy::Device(device);
        self
    }

    /// Decodes in software, whatever the preference says.
    pub fn in_software(mut self) -> Self {
        self.hardware = HwPolicy::Software;
        self
    }

    /// Keeps a wide or HDR source deep; see [`DecodeOptions::deep`].
    pub fn deep(mut self, deep: bool) -> Self {
        self.deep = deep;
        self
    }

    /// Reads the picture as `range`, whatever the file says; `None` goes
    /// back to the file's tag. See [`DecodeOptions::color_range`].
    pub fn in_range(mut self, range: Option<ColorRange>) -> Self {
        self.color_range = range;
        self
    }
}

/// The levels a picture's numbers span: video range, black at 16 and
/// white at 235 of 255, which is what broadcast, cameras and every
/// player expect; or full range, 0 to 255, which screen recorders and
/// some phones write. A file tagged the wrong one, or tagged nothing and
/// holding the other, shows grey where it should show black or clips
/// its shadows and highlights: the washed-out or crushed picture.
/// https://github.com/jub0t/Concat/issues/103
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum ColorRange {
    /// 16-235: "tv", "MPEG", "video" or "limited" range. The default
    /// everywhere, and what an export writes unless told otherwise.
    #[default]
    Limited,
    /// 0-255: "pc", "JPEG" or "full" range.
    Full,
}

impl ColorRange {
    /// Every range, in the order a menu lists them.
    pub const ALL: [ColorRange; 2] = [ColorRange::Limited, ColorRange::Full];

    /// The range a stream is taken to span when its file says nothing,
    /// read off what the codec and its pixels are by convention - the
    /// call Resolve's "Auto" makes. JPEG and the picture formats are full
    /// range by definition, as is anything RGB rather than YCbCr: there
    /// is no matrix for RGB to be limited under. Every YCbCr video codec
    /// is limited unless tagged otherwise, which is what a player assumes
    /// and what a camera writes. A screen recording holding full-range
    /// pixels and saying nothing is the one case this cannot know, and is
    /// what the override is for.
    /// https://github.com/jub0t/Concat/issues/103
    pub fn implied(codec: ffmpeg::codec::Id, pixel: Pixel) -> ColorRange {
        use ffmpeg::codec::Id;
        let picture = matches!(
            codec,
            Id::MJPEG | Id::PNG | Id::APNG | Id::BMP | Id::GIF | Id::TIFF | Id::WEBP
        );
        // The `j` formats are libavcodec's own way of saying full range;
        // a hardware decoder hands the same stream back as plain NV12,
        // which is why the codec is asked as well as the pixels.
        let full_pixels = matches!(
            pixel,
            Pixel::YUVJ420P
                | Pixel::YUVJ422P
                | Pixel::YUVJ444P
                | Pixel::YUVJ440P
                | Pixel::YUVJ411P
                | Pixel::RGB24
                | Pixel::BGR24
                | Pixel::RGBA
                | Pixel::BGRA
                | Pixel::ARGB
                | Pixel::ABGR
                | Pixel::ZRGB
                | Pixel::ZBGR
                | Pixel::RGB8
                | Pixel::BGR8
                | Pixel::PAL8
                | Pixel::RGB48BE
                | Pixel::RGB48LE
                | Pixel::RGBA64BE
                | Pixel::RGBA64LE
                | Pixel::RGB565BE
                | Pixel::RGB565LE
                | Pixel::RGB555BE
                | Pixel::RGB555LE
                | Pixel::GBRP
                | Pixel::GBRAP
                | Pixel::GBRP10BE
                | Pixel::GBRP10LE
                | Pixel::GBRP12BE
                | Pixel::GBRP12LE
                | Pixel::GBRP16BE
                | Pixel::GBRP16LE
                | Pixel::GBRAP10BE
                | Pixel::GBRAP10LE
                | Pixel::GBRAP12BE
                | Pixel::GBRAP12LE
                | Pixel::GBRAP16BE
                | Pixel::GBRAP16LE
                | Pixel::X2RGB10LE
                | Pixel::X2RGB10BE
                | Pixel::X2BGR10LE
                | Pixel::X2BGR10BE
        );
        if picture || full_pixels {
            ColorRange::Full
        } else {
            ColorRange::Limited
        }
    }

    /// The name a document or a request stores.
    pub fn name(self) -> &'static str {
        match self {
            ColorRange::Limited => "limited",
            ColorRange::Full => "full",
        }
    }

    /// The range a stored name means, or `None` for one nobody stores.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "limited" | "tv" | "video" | "mpeg" => Some(ColorRange::Limited),
            "full" | "pc" | "jpeg" => Some(ColorRange::Full),
            _ => None,
        }
    }

    /// What the standard is called on a label.
    pub fn label(self) -> &'static str {
        match self {
            ColorRange::Limited => "Limited",
            ColorRange::Full => "Full",
        }
    }

    /// libavcodec's spelling.
    pub fn as_ffmpeg(self) -> ffmpeg::color::Range {
        match self {
            ColorRange::Limited => ffmpeg::color::Range::MPEG,
            ColorRange::Full => ffmpeg::color::Range::JPEG,
        }
    }

    /// libavcodec's spelling read back: `None` for a stream that says
    /// nothing, or something neither of these.
    pub fn from_ffmpeg(range: ffmpeg::color::Range) -> Option<Self> {
        match range {
            ffmpeg::color::Range::MPEG => Some(ColorRange::Limited),
            ffmpeg::color::Range::JPEG => Some(ColorRange::Full),
            _ => None,
        }
    }

    /// The `scale` filter's word for it.
    pub(super) fn scale_name(self) -> &'static str {
        match self {
            ColorRange::Limited => "tv",
            ColorRange::Full => "pc",
        }
    }
}

/// How a stream says its colour is encoded: the tags in its container,
/// as libavcodec reads them. Unspecified where it says nothing, which is
/// most SD and a lot of HD, and then it is taken for BT.709.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ColorSignal {
    /// The gamut.
    pub primaries: ffmpeg::color::Primaries,
    /// The transfer curve: BT.709 for SDR, PQ or HLG for HDR.
    pub transfer: ffmpeg::color::TransferCharacteristic,
    /// The YCbCr matrix.
    pub matrix: ffmpeg::color::Space,
    /// Video (16-235) or full range.
    pub range: ffmpeg::color::Range,
    /// `range` is a reading of the codec rather than the file's tag or
    /// the caller's word: the file said nothing, and
    /// [`ColorRange::implied`] answered for it. The frames then carry no
    /// tag either, so a full reading has to be told to the fit by name.
    pub implied: bool,
}

impl ColorSignal {
    /// Whether the picture is outside BT.709 as the engine works in it:
    /// an HDR transfer, or the BT.2020 gamut. Both need converting on
    /// the way in, or they arrive flat, dim and the wrong colour - the
    /// 10-bit PQ file from a phone, decoded as if it were a 709 one.
    pub fn is_wide(&self) -> bool {
        use ffmpeg::color::{Primaries, TransferCharacteristic as Transfer};
        matches!(self.transfer, Transfer::SMPTE2084 | Transfer::ARIB_STD_B67)
            || self.primaries == Primaries::BT2020
    }

    /// Whether the transfer is a high dynamic range one: PQ or HLG.
    pub fn is_hdr(&self) -> bool {
        use ffmpeg::color::TransferCharacteristic as Transfer;
        matches!(self.transfer, Transfer::SMPTE2084 | Transfer::ARIB_STD_B67)
    }

    /// The `scale` filter's arguments that bring a wide picture into
    /// BT.709: the source's tags named where it has them - `auto` reads
    /// the frames' own where it does not - and BT.709 out, tone-mapped
    /// perceptually rather than clipped. swscale has done this itself
    /// since FFmpeg 7.1, so it costs no library the bundles lack.
    pub(super) fn bt709_args(self) -> String {
        use ffmpeg::color::{Primaries, Range, Space, TransferCharacteristic as Transfer};
        let primaries = match self.primaries {
            Primaries::BT2020 => "bt2020",
            Primaries::BT709 => "bt709",
            Primaries::SMPTE432 => "smpte432",
            _ => "auto",
        };
        let transfer = match self.transfer {
            Transfer::SMPTE2084 => "smpte2084",
            Transfer::ARIB_STD_B67 => "arib-std-b67",
            Transfer::BT2020_10 => "bt2020-10",
            Transfer::BT2020_12 => "bt2020-12",
            Transfer::BT709 => "bt709",
            _ => "auto",
        };
        let matrix = match self.matrix {
            Space::BT2020NCL => "bt2020nc",
            Space::BT2020CL => "bt2020c",
            Space::BT709 => "bt709",
            _ => "auto",
        };
        let range = match self.range {
            Range::MPEG => "tv",
            Range::JPEG => "pc",
            _ => "auto",
        };
        format!(
            ":in_primaries={primaries}:in_transfer={transfer}:in_color_matrix={matrix}\
             :in_range={range}:out_primaries=bt709:out_transfer=bt709\
             :out_color_matrix=bt709:out_range=tv:intent=perceptual"
        )
    }

    /// What a deep frame of this source says it holds, when the source is
    /// one the compositor converts on the GPU: Rec. 2020 primaries, with
    /// PQ, HLG or a gamma. `None` for anything else - a P3 source, say -
    /// which keeps the eight-bit conversion here.
    pub fn deep_signal(&self) -> Option<Signal> {
        use ffmpeg::color::{Primaries, TransferCharacteristic as Transfer};
        match self.transfer {
            Transfer::SMPTE2084 => Some(Signal::Pq),
            Transfer::ARIB_STD_B67 => Some(Signal::Hlg),
            _ if self.primaries == Primaries::BT2020 => Some(Signal::SdrWide),
            _ => None,
        }
    }

    /// The `scale` filter's arguments for a deep frame: the source's own
    /// matrix and range, to RGB and nothing more - its primaries and
    /// transfer are left as they are, for the GPU to convert.
    pub(super) fn native_args(self) -> String {
        use ffmpeg::color::{Range, Space};
        let matrix = match self.matrix {
            Space::BT2020CL => "bt2020c",
            Space::BT709 => "bt709",
            _ => "bt2020nc",
        };
        let range = match self.range {
            Range::JPEG => "pc",
            _ => "tv",
        };
        format!(":in_color_matrix={matrix}:in_range={range}")
    }
}

