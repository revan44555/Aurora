// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Public codec choices and the settings shared by encoder backends.

use std::sync::OnceLock;

use ffmpeg_the_third::codec::encoder;

use crate::decode::ColorRange;

use super::{
    encodable_among, ffi, leads_with_hardware, opens_here, probed, switched_on,
    takes_ten_bits,
};

/// The codecs an export can be asked for, by the name of the standard, not
/// of an encoder: which encoder makes it is the platform's business - see
/// [`VideoCodec::encoders`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VideoCodec {
    /// H.264 / AVC: plays everywhere, the largest files.
    #[default]
    H264,
    /// H.265 / HEVC: about half the size of H.264 at the same quality; the
    /// phones' and cameras' own format, and the one Apple's hardware
    /// encodes.
    Hevc,
    /// AV1: smaller again, royalty-free, the web's; slower to encode in
    /// software and not every old device plays it.
    Av1,
    /// Apple ProRes 4444 in a `.mov`, with its alpha: the file other
    /// editors - Premiere, Resolve, Final Cut, CapCut on a desktop - take
    /// a transparent overlay in. Ten bits, its quality set by the profile
    /// rather than a CRF, and very large: about forty times H.264.
    ProRes4444,
    /// VP9 with an alpha layer in a `.webm`: a transparent overlay for a
    /// web page or OBS, a small fraction of ProRes' size. Eight bits.
    Vp9Alpha,
}

impl VideoCodec {
    /// Every codec, in the order a menu lists them: the three that make an
    /// ordinary `.mp4`, then the two that keep a transparent frame's alpha.
    pub const ALL: [VideoCodec; 5] = [
        VideoCodec::H264,
        VideoCodec::Hevc,
        VideoCodec::Av1,
        VideoCodec::ProRes4444,
        VideoCodec::Vp9Alpha,
    ];

    /// The name a document or a request stores.
    pub fn name(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::Hevc => "hevc",
            VideoCodec::Av1 => "av1",
            VideoCodec::ProRes4444 => "prores-4444",
            VideoCodec::Vp9Alpha => "vp9-alpha",
        }
    }

    /// The codec a stored name means, or `None` for one nobody stores.
    /// Plain "vp9" is not taken for the alpha one: a VP9 file without alpha
    /// is a different request, and this one writes a second layer.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "h264" | "h.264" | "avc" => Some(VideoCodec::H264),
            "hevc" | "h265" | "h.265" => Some(VideoCodec::Hevc),
            "av1" => Some(VideoCodec::Av1),
            "prores-4444" | "prores_4444" | "prores4444" | "prores 4444" | "prores" => {
                Some(VideoCodec::ProRes4444)
            }
            "vp9-alpha" | "vp9_alpha" | "vp9alpha" | "vp9 alpha" => Some(VideoCodec::Vp9Alpha),
            _ => None,
        }
    }

    /// What the standard is called on a label.
    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
            VideoCodec::ProRes4444 => "ProRes 4444",
            VideoCodec::Vp9Alpha => "VP9 alpha",
        }
    }

    /// Whether a file in it keeps the frame's alpha: a transparent
    /// background stays transparent in the file, where the other three
    /// write every pixel opaque.
    pub fn keeps_alpha(self) -> bool {
        matches!(self, VideoCodec::ProRes4444 | VideoCodec::Vp9Alpha)
    }

    /// The container a file in it is written in, as the file's extension:
    /// "mp4" for H.264, HEVC and AV1, "mov" for ProRes and "webm" for VP9
    /// with alpha. An MP4 has no place for either alpha layer: ProRes is
    /// QuickTime's, and VP9's alpha rides in a Matroska block addition.
    pub fn container(self) -> &'static str {
        match self {
            VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Av1 => "mp4",
            VideoCodec::ProRes4444 => "mov",
            VideoCodec::Vp9Alpha => "webm",
        }
    }

    /// Whether the codec is steered by a CRF or a bitrate at all. ProRes is
    /// not: its profile is the quality, and an export's rate mode, bitrate
    /// and CRF are left unused.
    pub fn rate_controlled(self) -> bool {
        self != VideoCodec::ProRes4444
    }

    /// The FFmpeg encoders that make this codec, best first; an export
    /// takes the first that is linked and opens.
    ///
    /// A phone has its platform's hardware and nothing else: its FFmpeg is
    /// built LGPL with MediaCodec or VideoToolbox and none of the GPL
    /// encoders (scripts/ffmpeg-mobile.sh), and its cores are no match for
    /// its chip anyway.
    ///
    /// The alpha codecs have one encoder each, on the CPU everywhere:
    /// FFmpeg's own ProRes encoder, which every build carries, a phone's
    /// too, and libvpx for VP9, which the desktops' GPL builds and Homebrew
    /// link and a phone's LGPL build does not. No hardware encoder here
    /// takes an alpha layer.
    ///
    /// On a desktop the software encoders lead, and the machine's own
    /// comes after them for an FFmpeg built without them. With `hardware`,
    /// the GPU's leads for HEVC and AV1: VideoToolbox on macOS, and on
    /// Windows and Linux NVIDIA's NVENC, Intel's Quick Sync and AMD's AMF,
    /// in that order - many times faster than x265 and, at these rates, as
    /// good to look at. Whichever of those the machine has no chip for
    /// does not open, and the export takes the next. H.264 stays with x264
    /// wherever it is linked: the hardware H.264 encoders spend noticeably
    /// more bits for the same picture, and H.264 is the choice made for
    /// compatibility, not speed. Media Foundation, Windows' own, is last:
    /// it runs on whatever the machine has, and says little about how.
    pub fn encoders(self, hardware: bool) -> &'static [&'static str] {
        match self {
            VideoCodec::ProRes4444 => return &["prores_ks"],
            VideoCodec::Vp9Alpha => return &["libvpx-vp9"],
            VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Av1 => {}
        }
        let macos = cfg!(target_os = "macos");
        let windows = cfg!(target_os = "windows");
        if cfg!(target_os = "android") {
            return match self {
                VideoCodec::H264 => &["h264_mediacodec"],
                VideoCodec::Hevc => &["hevc_mediacodec"],
                VideoCodec::Av1 => &["av1_mediacodec"],
                VideoCodec::ProRes4444 | VideoCodec::Vp9Alpha => &[],
            };
        }
        if cfg!(target_os = "ios") {
            return match self {
                VideoCodec::H264 => &["h264_videotoolbox"],
                VideoCodec::Hevc => &["hevc_videotoolbox"],
                VideoCodec::Av1 | VideoCodec::ProRes4444 | VideoCodec::Vp9Alpha => &[],
            };
        }
        match self {
            VideoCodec::H264 if macos => &["libx264", "h264_videotoolbox"],
            VideoCodec::H264 if windows => {
                &["libx264", "h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"]
            }
            VideoCodec::H264 => &["libx264", "h264_nvenc", "h264_qsv", "h264_amf"],
            VideoCodec::Hevc if hardware && macos => &["hevc_videotoolbox", "libx265"],
            VideoCodec::Hevc if macos => &["libx265", "hevc_videotoolbox"],
            VideoCodec::Hevc if hardware && windows => {
                &["hevc_nvenc", "hevc_qsv", "hevc_amf", "libx265", "hevc_mf"]
            }
            VideoCodec::Hevc if windows => {
                &["libx265", "hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_mf"]
            }
            VideoCodec::Hevc if hardware => &["hevc_nvenc", "hevc_qsv", "hevc_amf", "libx265"],
            VideoCodec::Hevc => &["libx265", "hevc_nvenc", "hevc_qsv", "hevc_amf"],
            VideoCodec::Av1 if macos => &["libsvtav1", "libaom-av1"],
            VideoCodec::Av1 if hardware => {
                &["av1_nvenc", "av1_qsv", "av1_amf", "libsvtav1", "libaom-av1"]
            }
            VideoCodec::Av1 => &["libsvtav1", "libaom-av1", "av1_nvenc", "av1_qsv", "av1_amf"],
            VideoCodec::ProRes4444 | VideoCodec::Vp9Alpha => &[],
        }
    }

    /// The encoders for it the linked FFmpeg carries, best first, less any
    /// the environment has switched off (see [`switched_on`]).
    pub(super) fn linked(self, hardware: bool, ten_bit: bool) -> impl Iterator<Item = &'static str> {
        ffi::init();
        self.encoders(hardware)
            .iter()
            .copied()
            .filter(move |name| !ten_bit || takes_ten_bits(name))
            .filter(|name| switched_on(name, |key| std::env::var_os(key)))
            .filter(|name| encoder::find_by_name(name).is_some())
    }

    /// Whether the linked FFmpeg carries an encoder for it.
    pub fn available(self) -> bool {
        self.linked(true, false).next().is_some()
    }

    /// Whether an export in it would open here: an encoder for it is
    /// linked and, where that is the platform's hardware, the chip takes
    /// it. Linked is not enough on a phone: its FFmpeg carries MediaCodec's
    /// encoder for every codec, and few phones have an AV1 one.
    ///
    /// The export sheet asks this on its first publish, before the window
    /// shows, so it opens as little as it can: a linked software encoder
    /// answers on its own, and nothing is opened at all on a desktop. See
    /// [`encodable_among`] for the rest. A hardware encoder that is asked
    /// is opened once, at 720p, and the answer kept for the process.
    pub fn encodable(self) -> bool {
        static KNOWN: [OnceLock<bool>; VideoCodec::ALL.len()] =
            [const { OnceLock::new() }; VideoCodec::ALL.len()];
        let slot = VideoCodec::ALL
            .iter()
            .position(|codec| *codec == self)
            .expect("every codec is in ALL");
        *KNOWN[slot].get_or_init(|| {
            encodable_among(self.linked(true, false), |name| opens_here(self, name))
        })
    }

    /// Whether it can be written at ten bits here: some linked encoder for
    /// it takes ten-bit pictures. Not on a phone, whose encoders FFmpeg
    /// feeds eight bits only. ProRes is ten bits whether asked or not; VP9
    /// with alpha is eight, as libvpx takes its alpha layer at eight only.
    pub fn ten_bit_available(self) -> bool {
        self.linked(true, true).next().is_some()
    }

    /// Whether the encoder an export would pick first is the platform's
    /// hardware rather than the CPU: the first linked one that is software
    /// or opens here. A desktop FFmpeg links NVENC, Quick Sync and AMF
    /// whatever GPU is in the box, so linked alone would say hardware on a
    /// machine that encodes on the CPU.
    ///
    /// The export sheet asks this on every publish, on the UI thread, so a
    /// vendor's encoder is never opened for it: only an export opens one,
    /// and what that export found is the answer from then on. Until then
    /// the sheet says nothing about hardware. See [`leads_with_hardware`].
    pub fn hardware_encoded(self, hardware: bool, ten_bit: bool) -> bool {
        leads_with_hardware(self.linked(hardware, ten_bit), probed, |name| {
            opens_here(self, name)
        })
    }

    /// Bytes per second relative to H.264 at the same quality, for a size
    /// estimate: the rule of thumb the codecs are chosen by. ProRes is not
    /// steered by a rate at all - its profile comes to about 330 Mb/s for
    /// a 1080p30 4444, some forty times H.264 - and VP9's alpha layer adds
    /// about a third to its picture.
    pub fn size_factor(self) -> f32 {
        match self {
            VideoCodec::H264 => 1.0,
            VideoCodec::Hevc => 0.6,
            VideoCodec::Av1 => 0.5,
            VideoCodec::ProRes4444 => 40.0,
            VideoCodec::Vp9Alpha => 0.8,
        }
    }
}

/// How the encoder is told what rate to hold. VBR leaves the bitrate free
/// and asks for a quality (the CRF); CBR pins one target, at the cost of
/// some quality in the busy seconds. VBR is what every export used to be,
/// and stays the default.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RateMode {
    /// Quality first: the encoder picks a bitrate per frame. `bitrate_kbps`
    /// is unused.
    #[default]
    Vbr,
    /// Size first: `bitrate_kbps` is the target and the encoder keeps to it.
    /// A phone's encoder is handed the target in VBR instead, as its own
    /// CBR can starve an export (see `open_video`).
    Cbr,
    /// A file's: `bitrate_kbps` is the average the encoder aims for, and a
    /// busy passage may reach half again as much, so the size is known
    /// before the render and a calm passage is not padded to the target.
    /// What every editor's bitrate setting means, and what the export
    /// sheet asks for.
    Average,
}

impl RateMode {
    /// The name a document or a request stores.
    pub fn name(self) -> &'static str {
        match self {
            RateMode::Vbr => "vbr",
            RateMode::Cbr => "cbr",
            RateMode::Average => "average",
        }
    }

    /// Every mode, in the order a menu lists them.
    pub const ALL: [RateMode; 3] = [RateMode::Vbr, RateMode::Cbr, RateMode::Average];
}

/// Encoder settings.
#[derive(Clone, Debug)]
pub struct EncodeOptions {
    /// What to encode to.
    pub codec: VideoCodec,
    /// x264's speed/size tradeoff, by x264's names; the other encoders
    /// are handed their own equivalent.
    pub preset: String,
    /// Constant rate factor on x264's scale, lower being better quality
    /// and a bigger file; the other encoders are handed their own
    /// equivalent.
    pub crf: u8,
    /// VBR (the CRF carries the quality) or CBR (the bitrate is the
    /// target). Default VBR, so an unchanged export means an unchanged
    /// file.
    pub rate_mode: RateMode,
    /// Target bitrate in kilobits per second, used when `rate_mode` is
    /// CBR. Zero means "not set" and the encoder falls back to VBR.
    pub bitrate_kbps: u32,
    /// Ten bits a channel rather than eight: no banding in a sky or a
    /// gradient, at a few percent more file. H.264 at ten bits plays on
    /// less than HEVC or AV1 at ten bits do.
    pub ten_bit: bool,
    /// The levels the file is written in and tagged with: video range,
    /// 16-235, which every player and YouTube expect, or full range,
    /// 0-255, for screen content bound for a PC player that reads the
    /// tag. The RGB to YUV conversion follows the choice, so the tag is
    /// true either way. Video range unless told otherwise.
    /// https://github.com/jub0t/Concat/issues/103
    pub color_range: ColorRange,
    /// Let the platform's hardware encoder lead where there is one; see
    /// [`VideoCodec::encoders`].
    pub hardware: bool,
    /// Threads the encoder may use, or zero to let it count the cores.
    /// Zero for an export; a few for a proxy written while the editor is
    /// in use.
    pub threads: u16,
    /// The CPU and nothing else: no hardware encoder is opened, and on a
    /// phone its chip is passed over for Android's own software component.
    /// For an export going again after the hardware encoder stopped taking
    /// frames part way through (see [`Error::Stalled`]); off otherwise.
    pub software_only: bool,
    /// A software component not to open: the one that went quiet part way
    /// through the last try, passed over so the next try opens another
    /// (see [`Error::Stalled`]). A name alone; nothing else changes.
    pub avoid_component: Option<String>,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            codec: VideoCodec::H264,
            preset: "medium".to_owned(),
            crf: 18,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            ten_bit: false,
            color_range: ColorRange::Limited,
            hardware: true,
            threads: 0,
            software_only: false,
            avoid_component: None,
        }
    }
}

