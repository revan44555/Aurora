// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::*;
    use crate::encode::RateMode;
    use crate::HwPolicy;

    /// A stream that starts late - MPEG-TS starts at 1.4 s by default, and
    /// the MTS files cameras write likewise - is read from its own first
    /// frame, and a seek lands where the caller meant.
    #[test]
    fn a_stream_that_starts_late_is_read_from_its_first_frame() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/starts-at-1.4s.ts");
        let mut decoder = Decoder::open(path, &DecodeOptions::default()).expect("opens");
        let first = decoder.next_frame().expect("decodes").expect("a frame");
        assert_eq!((first.width(), first.height()), (64, 64));
        let at = decoder.position().expect("a position").as_f64();
        assert!(at < 0.05, "the first frame is at {at}, not 1.4 s in");
        decoder.seek(Rational::new(1, 2)).expect("seeks");
        let _ = decoder.next_frame().expect("decodes").expect("a frame");
        let at = decoder.position().expect("a position").as_f64();
        assert!(
            (0.45..0.65).contains(&at),
            "after a seek to 0.5 s the frame is at {at}"
        );
    }

    /// A picture coded with wide pixels - HDV and AVCHD's 1440 across, DV's
    /// 720 - is probed and decoded at the width a player shows it, not
    /// squeezed into a pillarbox. The fixture codes 48 by 32 with pixels a
    /// third wider than tall, its left third white: shown 64 by 32, the
    /// white still a third of the width (#457).
    #[test]
    fn a_picture_of_wide_pixels_is_decoded_at_its_shown_width() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/wide-pixels-hdv.m2ts");
        let video = crate::probe(path)
            .expect("probes")
            .video
            .expect("a picture");
        assert_eq!((video.width, video.height), (64, 32));
        let mut decoder = Decoder::open(path, &DecodeOptions::default()).expect("opens");
        assert_eq!((decoder.width(), decoder.height()), (64, 32));
        let frame = decoder.next_frame().expect("decodes").expect("a frame");
        assert_eq!((frame.width(), frame.height()), (64, 32));
        let row: Vec<u8> = frame.pixels()[..64 * 4]
            .chunks_exact(4)
            .map(|pixel| pixel[0])
            .collect();
        let white = row.iter().filter(|&&level| level > 128).count();
        assert!(
            (19..=24).contains(&white),
            "{white} of 64 columns are white, not a third"
        );
    }

    /// A variable-rate recording that holds a still screen has no frame
    /// for the length of the pause. A seek into it lands on the picture on
    /// screen there - the last one before the pause - and not on the first
    /// one after it, seconds early. The fixture is white to 0.3 s, then has
    /// no frame until black starts at 2 s (#457).
    #[test]
    fn a_seek_into_a_still_screen_shows_the_picture_held_there() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/vfr-still-screen.mp4");
        let brightness = |frame: &Frame| frame.pixels()[0];
        let at = Rational::from_int(1);
        let options = DecodeOptions::default().in_software();
        let mut opened = Decoder::open(path, &options.clone().starting_at(at)).expect("opens");
        let held = opened.next_frame().expect("decodes").expect("a frame");
        assert!(
            brightness(&held) > 200,
            "the pause shows the white before it"
        );
        assert_eq!(opened.position(), Some(Rational::new(8, 30)));
        let next = opened.next_frame().expect("decodes").expect("a frame");
        assert!(brightness(&next) < 50, "and the black after it comes next");
        assert_eq!(opened.position(), Some(Rational::from_int(2)));

        let mut paced = Decoder::open(
            path,
            &options.clone().starting_at(at).at_rate(FrameRate::THIRTY),
        )
        .expect("opens paced");
        let frames = drain(&mut paced);
        assert_eq!(frames.len(), 39, "1 s to 2.3 s at 30 fps");
        let white = frames
            .iter()
            .take_while(|(_, frame)| brightness(frame) > 200);
        assert_eq!(white.count(), 30, "white until the black starts at 2 s");

        // Past the last frame, the last frame is the one on screen.
        let mut late =
            Decoder::open(path, &options.starting_at(Rational::from_int(5))).expect("opens");
        let last = late.next_frame().expect("decodes").expect("the last frame");
        assert!(brightness(&last) < 50);
        assert_eq!(late.position(), Some(Rational::new(68, 30)));
    }

    /// A WebM alpha layer is a second plane the built-in decoders do not
    /// read; without it the picture arrives opaque and covers the lanes
    /// below. Both flavours go through libvpx and keep it. See
    /// <https://github.com/jub0t/Concat/issues/429>.
    #[test]
    fn a_webm_alpha_layer_survives_the_decoder() {
        for fixture in ["alpha-vp8.webm", "alpha-vp9.webm"] {
            let path = format!("{}/fixtures/{fixture}", env!("CARGO_MANIFEST_DIR"));
            let options = DecodeOptions {
                hardware: HwPolicy::Software,
                ..DecodeOptions::default()
            };
            let mut decoder = Decoder::open(&path, &options).expect("opens");
            let frame = decoder.next_frame().expect("decodes").expect("a frame");
            let alphas: Vec<u8> = frame
                .pixels()
                .chunks_exact(4)
                .map(|pixel| pixel[3])
                .collect();
            assert!(alphas.contains(&255), "{fixture}: the square is opaque");
            assert!(
                alphas.iter().filter(|&&alpha| alpha < 8).count() > alphas.len() / 2,
                "{fixture}: the ground is clear"
            );
        }
    }

    /// VLC's stream output leaves an MP4's first picture out of its keyframe
    /// table, behind an edit list that starts the picture 14 ms in: a seek
    /// short of the second keyframe, 2 s in here, lands where the caller
    /// meant instead of failing.
    #[test]
    fn a_seek_before_the_second_keyframe_of_a_vlc_mp4_lands() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/vlc-first-picture-not-a-keyframe.mp4"
        );
        let mut decoder = Decoder::open(path, &DecodeOptions::default()).expect("opens");
        decoder.seek(Rational::from_int(1)).expect("seeks");
        let _ = decoder.next_frame().expect("decodes").expect("a frame");
        let at = decoder.position().expect("a position").as_f64();
        assert!(
            (0.95..1.15).contains(&at),
            "after a seek to 1 s the frame is at {at}"
        );
    }

    #[test]
    fn options_build_up() {
        let options = DecodeOptions::default()
            .starting_at(Rational::from_int(2))
            .limited_to(10)
            .scaled_to(640, 360);
        assert_eq!(options.start, Some(Rational::from_int(2)));
        assert_eq!(options.max_frames, Some(10));
        assert_eq!(options.size, Some((640, 360)));
    }

    #[test]
    fn a_filter_chain_is_fenced_by_the_guard_scale() {
        let options = DecodeOptions::default()
            .scaled_to(640, 360)
            .filtered("hue=s=0");
        assert_eq!(
            video_filter(0, &options, 640, 360, None),
            "scale=640:360:flags=bilinear,hue=s=0,scale=640:360:flags=bilinear,format=rgba",
        );
    }

    #[test]
    fn rotation_comes_first() {
        let options = DecodeOptions::default();
        assert!(video_filter(90, &options, 1080, 1920, None).starts_with("transpose=clock,"));
        assert!(video_filter(0, &options, 1920, 1080, None).starts_with("scale="));
    }

    #[test]
    fn a_wide_picture_is_brought_into_bt709_and_a_709_one_is_left_alone() {
        use ffmpeg::color::{Primaries, Range, Space, TransferCharacteristic as Transfer};
        let options = DecodeOptions::default();
        let sdr = ColorSignal {
            primaries: Primaries::BT709,
            transfer: Transfer::BT709,
            matrix: Space::BT709,
            range: Range::MPEG,
            implied: false,
        };
        assert!(!sdr.is_wide());
        assert_eq!(
            video_filter(0, &options, 640, 360, Some(&sdr)),
            "scale=640:360:flags=bilinear,format=rgba"
        );
        let hdr = ColorSignal {
            primaries: Primaries::BT2020,
            transfer: Transfer::SMPTE2084,
            matrix: Space::BT2020NCL,
            range: Range::MPEG,
            implied: false,
        };
        assert!(hdr.is_wide() && hdr.is_hdr());
        let spec = video_filter(0, &options, 640, 360, Some(&hdr));
        assert!(spec.starts_with("scale=640:360:flags=bilinear:in_primaries=bt2020:in_transfer=smpte2084:in_color_matrix=bt2020:in_range=tv:out_primaries=bt709"), "{spec}");
        assert!(spec.contains(":in_color_matrix=bt2020:"), "{spec}");
        assert!(!spec.contains("bt2020nc"), "{spec}");
        assert!(spec.contains("intent=perceptual,format=rgba"), "{spec}");

        // The deep GPU path uses the same scale filter. FFmpeg 8.0's
        // scale option table names BT.2020 non-constant-luminance "bt2020";
        // "bt2020nc" was added as an alias later.
        let deep = DecodeOptions::default().deep(true);
        let deep_spec = video_filter(0, &deep, 640, 360, Some(&hdr));
        assert!(deep_spec.contains(":in_color_matrix=bt2020:"), "{deep_spec}");
        assert!(!deep_spec.contains("bt2020nc"), "{deep_spec}");
        // wide gamut with an SDR curve converts too, and the untagged
        // half of it is left to the frames
        let wide = ColorSignal {
            primaries: Primaries::BT2020,
            transfer: Transfer::Unspecified,
            matrix: Space::Unspecified,
            range: Range::Unspecified,
            implied: false,
        };
        assert!(wide.is_wide() && !wide.is_hdr());
        assert!(
            video_filter(0, &options, 64, 64, Some(&wide))
                .contains(":in_transfer=auto:in_color_matrix=auto:in_range=auto:")
        );
    }

    /// With no tag and no override, the codec's convention names the
    /// range: JPEG, the picture formats and anything RGB are full, and a
    /// YCbCr video codec is limited - even one a hardware decoder has
    /// handed back as plain NV12.
    #[test]
    fn an_untagged_stream_takes_its_codecs_range() {
        use ffmpeg::codec::Id;
        assert_eq!(
            ColorRange::implied(Id::MJPEG, Pixel::YUVJ420P),
            ColorRange::Full
        );
        assert_eq!(
            ColorRange::implied(Id::MJPEG, Pixel::NV12),
            ColorRange::Full
        );
        assert_eq!(
            ColorRange::implied(Id::H264, Pixel::YUVJ420P),
            ColorRange::Full
        );
        assert_eq!(ColorRange::implied(Id::PNG, Pixel::RGBA), ColorRange::Full);
        assert_eq!(
            ColorRange::implied(Id::RAWVIDEO, Pixel::BGRA),
            ColorRange::Full
        );
        assert_eq!(
            ColorRange::implied(Id::H264, Pixel::YUV420P),
            ColorRange::Limited
        );
        assert_eq!(
            ColorRange::implied(Id::HEVC, Pixel::YUV420P10LE),
            ColorRange::Limited
        );
        assert_eq!(
            ColorRange::implied(Id::RAWVIDEO, Pixel::NV12),
            ColorRange::Limited
        );
        assert_eq!(
            ColorRange::implied(Id::None, Pixel::None),
            ColorRange::Limited
        );
    }

    /// An implied full range is named to the fit, because the frames
    /// carry no tag to read; an implied limited one is left unsaid, since
    /// unsaid already means limited; a tagged one is the frames' to say;
    /// and an override still beats the reading.
    #[test]
    fn an_implied_full_range_reaches_the_filter() {
        use ffmpeg::color::{Primaries, Range, Space, TransferCharacteristic as Transfer};
        let options = DecodeOptions::default().scaled_to(640, 360);
        let signal = |range, implied| ColorSignal {
            primaries: Primaries::BT709,
            transfer: Transfer::BT709,
            matrix: Space::BT709,
            range,
            implied,
        };
        assert_eq!(
            video_filter(0, &options, 640, 360, Some(&signal(Range::JPEG, true))),
            "scale=640:360:flags=bilinear:in_range=pc,format=rgba"
        );
        assert_eq!(
            video_filter(0, &options, 640, 360, Some(&signal(Range::MPEG, true))),
            "scale=640:360:flags=bilinear,format=rgba"
        );
        assert_eq!(
            video_filter(0, &options, 640, 360, Some(&signal(Range::JPEG, false))),
            "scale=640:360:flags=bilinear,format=rgba"
        );
        let limited = options.clone().in_range(Some(ColorRange::Limited));
        assert_eq!(
            video_filter(0, &limited, 640, 360, Some(&signal(Range::JPEG, true))),
            "scale=640:360:flags=bilinear:in_range=tv,format=rgba"
        );
    }

    /// A range the caller names is the range the picture is read as: on
    /// an SDR file it is the one term added to the fit, on a wide one it
    /// replaces the file's tag among the conversion's terms, and with no
    /// override nothing is said and the frames' own tag decides.
    /// https://github.com/jub0t/Concat/issues/103
    #[test]
    fn a_named_range_overrides_the_files_tag() {
        use ffmpeg::color::{Primaries, Range, Space, TransferCharacteristic as Transfer};
        let sdr = ColorSignal {
            primaries: Primaries::BT709,
            transfer: Transfer::BT709,
            matrix: Space::BT709,
            range: Range::MPEG,
            implied: false,
        };
        let full = DecodeOptions::default()
            .scaled_to(640, 360)
            .in_range(Some(ColorRange::Full));
        assert_eq!(
            video_filter(0, &full, 640, 360, Some(&sdr)),
            "scale=640:360:flags=bilinear:in_range=pc,format=rgba"
        );
        let limited = DecodeOptions::default()
            .scaled_to(640, 360)
            .in_range(Some(ColorRange::Limited));
        assert_eq!(
            video_filter(0, &limited, 640, 360, Some(&sdr)),
            "scale=640:360:flags=bilinear:in_range=tv,format=rgba"
        );
        let untold = DecodeOptions::default().scaled_to(640, 360);
        assert_eq!(
            video_filter(0, &untold, 640, 360, Some(&sdr)),
            "scale=640:360:flags=bilinear,format=rgba",
            "with no override the filter says nothing about range"
        );
        // On a wide picture the override has already replaced the signal's
        // range by the time the filter is built; the filter reads the
        // signal it is given.
        let hdr_full = ColorSignal {
            primaries: Primaries::BT2020,
            transfer: Transfer::SMPTE2084,
            matrix: Space::BT2020NCL,
            range: ColorRange::Full.as_ffmpeg(),
            implied: false,
        };
        assert!(
            video_filter(0, &full, 640, 360, Some(&hdr_full)).contains(":in_range=pc:"),
            "a wide picture carries the range among its conversion terms"
        );
        assert_eq!(ColorRange::parse("PC"), Some(ColorRange::Full));
        assert_eq!(ColorRange::parse("video"), Some(ColorRange::Limited));
        assert_eq!(ColorRange::parse("wide"), None);
        assert_eq!(ColorRange::from_ffmpeg(Range::JPEG), Some(ColorRange::Full));
        assert_eq!(ColorRange::from_ffmpeg(Range::Unspecified), None);
        for range in ColorRange::ALL {
            assert_eq!(ColorRange::parse(range.name()), Some(range));
            assert_eq!(ColorRange::from_ffmpeg(range.as_ffmpeg()), Some(range));
        }
    }

    /// A PQ-tagged ten-bit HEVC file, made with the encoder's own machinery,
    /// decodes through the tone-map to frames that are neither the black
    /// nor the blown-out white a curve mismatch gives.
    #[test]
    fn an_hdr_file_decodes_through_the_tone_map() {
        use crate::encode::{EncodeOptions, Encoder, FrameSink, VideoCodec};
        use ffmpeg::color::{Primaries, Space, TransferCharacteristic as Transfer};
        if !VideoCodec::Hevc.available() {
            eprintln!("no HEVC encoder in the linked FFmpeg; skipped");
            return;
        }
        let path = std::env::temp_dir().join("concat-decode-hdr-test.mp4");
        let options = EncodeOptions {
            codec: VideoCodec::Hevc,
            preset: "ultrafast".to_owned(),
            crf: 20,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            ten_bit: true,
            color_range: ColorRange::Limited,
            hardware: false,
            threads: 0,
            software_only: false,
            avoid_component: None,
        };
        let mut encoder = Encoder::create_tagged(
            &path,
            64,
            64,
            FrameRate::THIRTY,
            &options,
            (Primaries::BT2020, Transfer::SMPTE2084, Space::BT2020NCL),
        )
        .expect("an HEVC encoder");
        let mut frame = Frame::black(64, 64);
        frame.fill([180, 180, 180, 255]);
        for _ in 0..3 {
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");

        let mut decoder = Decoder::open(&path, &DecodeOptions::default()).expect("opens");
        assert!(decoder.color().is_hdr(), "{:?}", decoder.color());
        let decoded = decoder.next_frame().expect("decodes").expect("a frame");
        let luma = decoded.pixels()[0];
        assert!(luma > 8 && luma < 250, "tone-mapped grey came out {luma}");

        // Asked deep, the same file comes out in its own signal at sixteen
        // bits a channel, its grey where it was written - about 180 of 255
        // of full scale - rather than tone-mapped.
        let mut deep = Decoder::open(&path, &DecodeOptions::default().deep(true)).expect("opens");
        let frame = deep.next_frame().expect("decodes").expect("a frame");
        assert_eq!(frame.depth(), concat_core::frame::Depth::Sixteen);
        assert_eq!(frame.signal(), concat_core::frame::Signal::Pq);
        assert_eq!(frame.pixels().len(), 64 * 64 * 8);
        let channel = |at: usize| u16::from_le_bytes([frame.pixels()[at], frame.pixels()[at + 1]]);
        let (r, g, b) = (channel(0), channel(2), channel(4));
        let written = 180.0 / 255.0 * 65535.0;
        for value in [r, g, b] {
            assert!(
                (f64::from(value) - written).abs() < 65535.0 * 0.03,
                "the deep grey came out {r}, {g}, {b}"
            );
        }

        // A chain runs on eight bits, so it keeps the tone-mapped frame.
        let mut chained = Decoder::open(
            &path,
            &DecodeOptions::default().deep(true).filtered("negate"),
        )
        .expect("opens");
        let frame = chained.next_frame().expect("decodes").expect("a frame");
        assert_eq!(frame.depth(), concat_core::frame::Depth::Eight);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_empty_chain_is_no_chain() {
        assert!(DecodeOptions::default().filtered("").filter_chain.is_none());
    }

    /// A chain that branches and rejoins with labels is the clip's own
    /// graph, and opens: the shape a bloom takes. A chain that is not a
    /// graph is an error at the parse, and never a panic.
    #[test]
    fn a_branching_chain_is_the_clips_own_graph_and_a_broken_one_is_an_error() {
        use crate::{EncodeOptions, Encoder, FrameSink};
        let path = std::env::temp_dir().join("concat-decode-chain-test.mp4");
        let mut encoder = Encoder::create(
            &path,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions {
                preset: "ultrafast".to_owned(),
                ..EncodeOptions::default()
            },
        )
        .expect("the linked FFmpeg encodes h264");
        for _ in 0..4 {
            encoder.write_frame(&Frame::black(64, 64)).expect("writes");
        }
        encoder.finish().expect("finishes");

        let bloom = "split[a][b];[b]gblur=sigma=2[c];[a][c]blend=all_mode=screen";
        let mut decoder = Decoder::open(
            &path,
            &DecodeOptions::default().scaled_to(64, 64).filtered(bloom),
        )
        .expect("a branching chain opens");
        let frame = decoder.next_frame().expect("decodes through the graph");
        assert!(frame.is_some(), "the bloom gives a frame back");

        let mut broken = Decoder::open(
            &path,
            &DecodeOptions::default()
                .scaled_to(64, 64)
                .filtered("nosuchfilter=1"),
        )
        .expect("the file opens; the graph is built on the first frame");
        assert!(broken.next_frame().is_err(), "a chain that is not a graph");
        let _ = std::fs::remove_file(&path);
    }

    /// Frame threads hand frames back a few late; a seek must still land
    /// on exactly the frame it asked for, not one the threads had queued.
    #[test]
    fn a_seek_lands_on_the_same_frame_as_decoding_up_to_it() {
        use crate::{EncodeOptions, Encoder, FrameSink};
        let path = std::env::temp_dir().join("concat-decode-threads-test.mp4");
        let mut encoder = Encoder::create(
            &path,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions {
                preset: "ultrafast".to_owned(),
                ..EncodeOptions::default()
            },
        )
        .expect("the linked FFmpeg encodes h264");
        for index in 0..30u8 {
            // Every frame its own flat grey, so frames are told apart.
            let pixels = [index * 8, index * 8, index * 8, 255].repeat(64 * 64);
            let frame = Frame::from_rgba(64, 64, pixels).expect("a frame");
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");

        let options = DecodeOptions::default().scaled_to(64, 64);
        let mut walked = Decoder::open(&path, &options).expect("opens");
        let mut fifteenth = None;
        for _ in 0..=15 {
            fifteenth = walked.next_frame().expect("decodes");
        }
        let mut sought = Decoder::open(&path, &options.clone().starting_at(Rational::new(1, 2)))
            .expect("opens at half a second");
        let landed = sought.next_frame().expect("decodes").expect("a frame");
        let _ = std::fs::remove_file(&path);

        let fifteenth = fifteenth.expect("sixteen frames");
        let difference = fifteenth
            .pixels()
            .iter()
            .zip(landed.pixels())
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .max()
            .unwrap_or(0);
        assert!(
            difference <= 2,
            "the seek landed {difference} levels from frame 15"
        );
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_panic() {
        assert!(Decoder::open("does-not-exist.mp4", &DecodeOptions::default()).is_err());
    }

    /// An MPEG-TS seek lands on the picture asked for. The container has no
    /// index, and FFmpeg's search over its timestamps lands past the
    /// keyframe wanted - here, with the only keyframe at the top, past the
    /// end of the file - and the stream's first timestamp is 1.4 s in, so
    /// a seek to its very start found nothing either. A camera's MTS showed
    /// no picture anywhere in the paused preview, and an MPEG-2 .mpg began
    /// a group of pictures late (#457).
    #[test]
    fn a_transport_stream_seek_lands_on_the_picture_asked_for() {
        let path = grey_steps_in("transport", "ts");
        let options = DecodeOptions::default().scaled_to(64, 64).in_software();
        let walked = drain(&mut Decoder::open(&path, &options).expect("opens"));
        assert_eq!(walked.len(), 30, "every frame from the top");
        let mut reused = Decoder::open(&path, &options).expect("opens");
        for index in [15usize, 27, 0, 1, 15] {
            let at = Rational::new(index as i64, 30);
            let mut opened =
                Decoder::open(&path, &options.clone().starting_at(at)).expect("opens there");
            reused.seek(at).expect("seeks");
            for (how, decoder) in [("opened at", &mut opened), ("sought to", &mut reused)] {
                let landed = decoder
                    .next_frame()
                    .expect("decodes")
                    .unwrap_or_else(|| panic!("{how} frame {index}: no picture"));
                assert_eq!(decoder.position(), Some(at), "{how} frame {index}");
                let difference = worst_difference(&walked[index].1, &landed);
                assert!(
                    difference <= 2,
                    "{how} frame {index}: {difference} levels off the picture there"
                );
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    /// Matroska stamps frames in whole milliseconds, so most 30 fps frames
    /// say a fraction of a millisecond past their true instant - 67 ms for
    /// the one due at 66.7. The paced reader the export draws from still
    /// gives each output frame its own source frame, not the one before
    /// (#457).
    #[test]
    fn a_paced_read_of_millisecond_stamps_keeps_every_frame_in_its_place() {
        let path = grey_steps_in("milliseconds", "mkv");
        let options = DecodeOptions::default().scaled_to(64, 64).in_software();
        let walked = drain(&mut Decoder::open(&path, &options).expect("opens"));
        let paced = drain(
            &mut Decoder::open(&path, &options.clone().at_rate(FrameRate::THIRTY))
                .expect("opens paced"),
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(walked.len(), 30, "every frame");
        assert_eq!(paced.len(), 30, "a frame for every output instant");
        for (index, ((_, want), (_, got))) in walked.iter().zip(&paced).enumerate() {
            let difference = worst_difference(want, got);
            assert!(
                difference <= 2,
                "output frame {index} is {difference} levels off source frame {index}"
            );
        }
    }

    /// A thirty-frame H.264 file whose every frame is its own flat grey,
    /// for telling frames apart.
    fn grey_steps(name: &str) -> PathBuf {
        grey_steps_in(name, "mp4")
    }

    /// [`grey_steps`] in the container `extension` names.
    fn grey_steps_in(name: &str, extension: &str) -> PathBuf {
        use crate::{EncodeOptions, Encoder, FrameSink};
        let path = std::env::temp_dir().join(format!(
            "concat-decode-{name}-{}.{extension}",
            std::process::id()
        ));
        let mut encoder = Encoder::create(
            &path,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions {
                preset: "ultrafast".to_owned(),
                ..EncodeOptions::default()
            },
        )
        .expect("the linked FFmpeg encodes h264");
        for index in 0..30u8 {
            let pixels = [index * 8, index * 8, index * 8, 255].repeat(64 * 64);
            let frame = Frame::from_rgba(64, 64, pixels).expect("a frame");
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");
        path
    }

    /// Every frame and its instant, to the end.
    fn drain(decoder: &mut Decoder) -> Vec<(Option<Rational>, Frame)> {
        let mut frames = Vec::new();
        while let Some(frame) = decoder.next_frame().expect("decodes") {
            frames.push((decoder.position(), frame));
        }
        frames
    }

    /// The largest difference between two frames, over every channel.
    fn worst_difference(a: &Frame, b: &Frame) -> u32 {
        a.pixels()
            .iter()
            .zip(b.pixels())
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .max()
            .unwrap_or(0)
    }

    /// Insisting on software gives software, whatever the preference, and
    /// the frames are the frames.
    #[test]
    fn software_is_software_whatever_the_preference() {
        let path = grey_steps("software");
        let mut decoder =
            Decoder::open(&path, &DecodeOptions::default().in_software()).expect("opens");
        assert_eq!(decoder.hardware(), None);
        let frames = drain(&mut decoder);
        let _ = std::fs::remove_file(&path);
        assert_eq!(frames.len(), 30);
        assert_eq!(decoder.hardware(), None);
    }

    /// The device decodes the same frames at the same instants as the CPU:
    /// the same count, the same timestamps, and pixels within the rounding
    /// of a different colour conversion. A seek on the device lands where
    /// a seek on the CPU does. On a machine with the device, that is; on
    /// one without, the reader opens in software and the file still
    /// decodes whole.
    #[test]
    fn hardware_decode_matches_software_in_count_and_timing() {
        let path = grey_steps("hardware");
        let Some(device) = HwDevice::platform_default() else {
            return;
        };
        let software = DecodeOptions::default().scaled_to(64, 64).in_software();
        let hardware = DecodeOptions::default()
            .scaled_to(64, 64)
            .accelerated(device);

        let mut cpu = Decoder::open(&path, &software).expect("opens in software");
        let cpu_frames = drain(&mut cpu);
        let mut gpu = Decoder::open(&path, &hardware).expect("opens on the device");
        let gpu_frames = drain(&mut gpu);
        if cfg!(target_os = "macos") {
            assert_eq!(
                gpu.hardware(),
                Some(HwDevice::VideoToolbox),
                "a Mac decodes H.264 on VideoToolbox"
            );
        }

        assert_eq!(
            gpu_frames.len(),
            cpu_frames.len(),
            "the same number of frames"
        );
        for (index, ((cpu_at, cpu_frame), (gpu_at, gpu_frame))) in
            cpu_frames.iter().zip(&gpu_frames).enumerate()
        {
            assert_eq!(gpu_at, cpu_at, "frame {index} at the same instant");
            assert_eq!(
                (gpu_frame.width(), gpu_frame.height()),
                (cpu_frame.width(), cpu_frame.height())
            );
            let difference = worst_difference(cpu_frame, gpu_frame);
            assert!(
                difference <= 8,
                "frame {index} differs by {difference} levels between the device and the CPU"
            );
        }

        // A seek on the device lands on the same frame as one on the CPU.
        let mut sought = Decoder::open(&path, &hardware.clone().starting_at(Rational::new(1, 2)))
            .expect("opens at half a second on the device");
        let landed = sought.next_frame().expect("decodes").expect("a frame");
        let _ = std::fs::remove_file(&path);
        let (_, fifteenth) = &cpu_frames[15];
        let difference = worst_difference(fifteenth, &landed);
        assert!(
            difference <= 8,
            "the seek landed {difference} levels from frame 15"
        );
    }

    /// On a phone or the emulator, with a real file in
    /// `CONCAT_DEVICE_SAMPLE`: MediaCodec decodes it to the frames the CPU
    /// does - every frame of the first `CONCAT_DEVICE_FRAMES` (default 90)
    /// at the same instant, within the rounding of a colour conversion -
    /// and a seek forward, back and to the very start lands on the frame
    /// the CPU's seek lands on. Prints how long each took, which on the
    /// emulator measures its software MediaCodec and nothing a phone
    /// does. With `CONCAT_DEVICE_OUT`, writes the chip's frame at each
    /// seek there as a JPEG to look at.
    ///
    /// Built with `cargo test -p concat-media --no-run --target
    /// aarch64-linux-android`, pushed with the file to /data/local/tmp,
    /// and run there with `--ignored mediacodec`.
    #[test]
    #[ignore = "needs Android and a sample in CONCAT_DEVICE_SAMPLE"]
    fn mediacodec_decodes_a_real_file_as_the_cpu_does() {
        use std::time::Instant;
        let Some(path) = std::env::var_os("CONCAT_DEVICE_SAMPLE").map(PathBuf::from) else {
            return;
        };
        let count: usize = std::env::var("CONCAT_DEVICE_FRAMES")
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(90);
        let out = std::env::var_os("CONCAT_DEVICE_OUT").map(PathBuf::from);
        let chip = DecodeOptions::default().accelerated(HwDevice::MediaCodec);
        let cpu = DecodeOptions::default().in_software();

        let take = |options: &DecodeOptions| {
            let started = Instant::now();
            let mut decoder = Decoder::open(&path, options).expect("opens");
            let mut frames = Vec::new();
            while frames.len() < count {
                let Some(frame) = decoder.next_frame().expect("decodes") else {
                    break;
                };
                frames.push((decoder.position(), frame));
            }
            (decoder.hardware(), frames, started.elapsed())
        };
        // How long the platform's decoder takes to its first picture, the
        // number the first-picture deadline is measured against.
        {
            let started = Instant::now();
            let name = hardware::mediacodec_decoder(
                ffmpeg::format::input(&path)
                    .expect("opens")
                    .streams()
                    .best(ffmpeg::media::Type::Video)
                    .expect("a video stream")
                    .parameters()
                    .id(),
                Pixel::YUV420P,
            )
            .expect("a codec MediaCodec takes");
            let answered = first_picture_within(&path, name, std::time::Duration::from_secs(60));
            eprintln!(
                "{name}: first picture {} in {:?}",
                if answered { "came" } else { "did not come" },
                started.elapsed()
            );
        }
        let (on_chip, chip_frames, chip_took) = take(&chip);
        let (_, cpu_frames, cpu_took) = take(&cpu);
        assert_eq!(
            on_chip,
            Some(HwDevice::MediaCodec),
            "still on the chip at the end"
        );
        eprintln!(
            "{} frames of {}x{}: MediaCodec {chip_took:?}, CPU {cpu_took:?}",
            chip_frames.len(),
            chip_frames[0].1.width(),
            chip_frames[0].1.height()
        );
        assert_eq!(chip_frames.len(), cpu_frames.len());
        for (index, ((chip_at, chip_frame), (cpu_at, cpu_frame))) in
            chip_frames.iter().zip(&cpu_frames).enumerate()
        {
            assert_eq!(chip_at, cpu_at, "frame {index} at the same instant");
            let difference = worst_difference(chip_frame, cpu_frame);
            assert!(difference <= 8, "frame {index} differs by {difference}");
        }

        // Seeks on one open reader each, the way the pool's warm readers
        // take them: forward, back, forward again, and to the start.
        let mut chip_reader = Decoder::open(&path, &chip).expect("opens");
        let mut cpu_reader = Decoder::open(&path, &cpu).expect("opens");
        for (step, to) in [(7, 3), (1, 1), (5, 2), (0, 1), (11, 4)]
            .into_iter()
            .enumerate()
        {
            let to = Rational::new(to.0, to.1);
            let started = Instant::now();
            chip_reader.seek(to).expect("seeks");
            let landed = chip_reader.next_frame().expect("decodes").expect("a frame");
            let took = started.elapsed();
            cpu_reader.seek(to).expect("seeks");
            let wanted = cpu_reader.next_frame().expect("decodes").expect("a frame");
            assert_eq!(
                chip_reader.position(),
                cpu_reader.position(),
                "seek to {to:?}"
            );
            let difference = worst_difference(&landed, &wanted);
            eprintln!(
                "seek to {to:?} landed at {:?} in {took:?}, {difference} levels off",
                chip_reader.position()
            );
            assert!(
                difference <= 8,
                "the seek to {to:?} landed {difference} levels off"
            );
            if let Some(out) = &out {
                let jpeg = crate::encode::jpeg(&landed, 90).expect("encodes");
                std::fs::write(out.join(format!("seek-{step}.jpg")), jpeg).expect("writes");
            }
        }
        assert_eq!(chip_reader.hardware(), Some(HwDevice::MediaCodec));
    }

    /// The pacer sits on top of the device exactly as it does the CPU: a
    /// file paced to twice its rate gives the same frames either way.
    #[test]
    fn a_paced_hardware_decode_matches_a_paced_software_one() {
        let path = grey_steps("paced");
        let Some(device) = HwDevice::platform_default() else {
            return;
        };
        let rate = FrameRate::new(Rational::from_int(60));
        let software = DecodeOptions::default()
            .scaled_to(64, 64)
            .at_rate(rate)
            .in_software();
        let hardware = DecodeOptions::default()
            .scaled_to(64, 64)
            .at_rate(rate)
            .accelerated(device);
        let cpu_frames = drain(&mut Decoder::open(&path, &software).expect("opens"));
        let gpu_frames = drain(&mut Decoder::open(&path, &hardware).expect("opens"));
        let _ = std::fs::remove_file(&path);
        assert!(
            cpu_frames.len() >= 58,
            "thirty frames at sixty a second: {}",
            cpu_frames.len()
        );
        assert_eq!(gpu_frames.len(), cpu_frames.len());
        for (index, ((cpu_at, cpu_frame), (gpu_at, gpu_frame))) in
            cpu_frames.iter().zip(&gpu_frames).enumerate()
        {
            assert_eq!(gpu_at, cpu_at, "frame {index} at the same instant");
            assert!(worst_difference(cpu_frame, gpu_frame) <= 8, "frame {index}");
        }
    }

    /// A codec the device has no decoder for - a JPEG still, here - opens
    /// in software straight away, with the device asked for, and decodes.
    #[test]
    fn a_codec_the_device_lacks_decodes_in_software() {
        let path =
            std::env::temp_dir().join(format!("concat-decode-jpeg-{}.jpg", std::process::id()));
        let mut frame = Frame::black(64, 64);
        frame.fill([200, 40, 40, 255]);
        let bytes = crate::encode::jpeg(&frame, 90).expect("a jpeg");
        std::fs::write(&path, bytes).expect("writes the still");
        let device = HwDevice::platform_default().unwrap_or(HwDevice::VideoToolbox);
        let mut decoder = Decoder::open(&path, &DecodeOptions::default().accelerated(device))
            .expect("the still opens whatever the device says");
        assert_eq!(
            decoder.hardware(),
            None,
            "a JPEG is not the device's to decode"
        );
        let decoded = decoder.next_frame().expect("decodes").expect("the picture");
        let _ = std::fs::remove_file(&path);
        assert_eq!((decoded.width(), decoded.height()), (64, 64));
        let red = decoded.pixels()[0];
        assert!(red > 150, "the picture came through: red {red}");
    }

    /// A device the linked FFmpeg does not carry is asked for and quietly
    /// not used: the file decodes in software.
    #[test]
    fn a_device_the_library_lacks_means_software() {
        let path = grey_steps("absent");
        let absent = HwDevice::ALL
            .into_iter()
            .find(|device| !device.linked())
            .unwrap_or(HwDevice::Vaapi);
        let mut decoder =
            Decoder::open(&path, &DecodeOptions::default().accelerated(absent)).expect("opens");
        let frames = drain(&mut decoder);
        let _ = std::fs::remove_file(&path);
        assert_eq!(frames.len(), 30);
        assert_ne!(decoder.hardware(), Some(absent));
    }
