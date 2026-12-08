// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::*;

    /// A "try again" is not a failure: the finished packets are read out
    /// and the same frame is sent again, as often as it takes (#286: every
    /// H.264 export on an Android phone ended there). Any other error ends
    /// the send at once, and an encoder that never takes the frame is
    /// called stuck rather than waited on for ever.
    #[test]
    fn a_frame_the_encoder_is_not_ready_for_is_sent_again() {
        #[derive(Default)]
        struct Fake {
            refusals: u32,
            sends: u32,
            drains: u32,
        }
        let again = |error: &&str| *error == "again";
        let patience = std::time::Duration::from_secs(5);

        let mut busy = Fake {
            refusals: 3,
            ..Fake::default()
        };
        let sent = patiently(
            &mut busy,
            |fake| {
                fake.sends += 1;
                if fake.refusals > 0 {
                    fake.refusals -= 1;
                    Err("again")
                } else {
                    Ok(())
                }
            },
            again,
            |fake| {
                fake.drains += 1;
                Ok(())
            },
            patience,
        )
        .unwrap();
        assert_eq!(sent, Ok(()));
        assert_eq!((busy.sends, busy.drains), (4, 3));

        let mut broken = Fake::default();
        let sent = patiently(
            &mut broken,
            |fake| {
                fake.sends += 1;
                Err("invalid")
            },
            again,
            |fake| {
                fake.drains += 1;
                Ok(())
            },
            patience,
        )
        .unwrap();
        assert_eq!(sent, Err(Refused::Error("invalid")));
        assert_eq!((broken.sends, broken.drains), (1, 0));

        let mut stuck = Fake::default();
        let sent = patiently(
            &mut stuck,
            |_| Err("again"),
            again,
            |_| Ok(()),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(sent, Err(Refused::Stalled));
    }

    /// After the end of the stream, an encoder that says "try again" with
    /// frames still inside it (MediaCodec's) is read again until it says it
    /// has handed back the last, and one that hands back nothing for the
    /// whole of the patience is called stuck rather than taken as done.
    #[test]
    fn the_last_frames_are_waited_for() {
        let patience = std::time::Duration::from_secs(5);

        // Two empty reads, one with the tail, two more empty, then the end.
        let mut reads = vec![
            Drained::Ended,
            Drained::Again { packets: 0 },
            Drained::Again { packets: 0 },
            Drained::Again { packets: 3 },
            Drained::Again { packets: 0 },
            Drained::Again { packets: 0 },
        ];
        let mut asked = 0;
        let ended = until_ended(
            &mut reads,
            |reads| {
                asked += 1;
                Ok(reads.pop().expect("read past the end"))
            },
            patience,
        )
        .unwrap();
        assert!(ended);
        assert_eq!(asked, 6);

        let ended = until_ended(
            &mut (),
            |_| Ok(Drained::Again { packets: 0 }),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert!(!ended);

        let mut failing = ();
        let failed = until_ended(
            &mut failing,
            |_| {
                Err(Error::Ffi {
                    operation: "encode",
                    path: std::path::PathBuf::new(),
                    detail: "broken".into(),
                })
            },
            patience,
        );
        assert!(failed.is_err());
    }

    /// A constant-bitrate export opens with each software encoder and comes
    /// out near the rate asked for. Noise, so the content costs more than
    /// the target and the encoder has to hold it rather than coast under.
    #[test]
    fn a_cbr_export_opens_and_holds_its_rate() {
        let dir =
            std::env::temp_dir().join(format!("concat-media-cbr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        const KBPS: u32 = 2_000;
        const FRAMES: u32 = 60;
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let path = dir.join(format!("{}.mp4", codec.name()));
            let options = EncodeOptions {
                codec,
                preset: "ultrafast".to_owned(),
                rate_mode: RateMode::Cbr,
                bitrate_kbps: KBPS,
                hardware: false,
                ..EncodeOptions::default()
            };
            let mut encoder = Encoder::create(&path, 320, 180, FrameRate::THIRTY, &options)
                .unwrap_or_else(|error| panic!("{codec:?} CBR opens: {error}"));
            let mut frame = Frame::black(320, 180);
            let mut state = 0x2545_F491_4F6C_DD1D_u64;
            for _ in 0..FRAMES {
                for byte in frame.pixels_mut() {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    *byte = state as u8;
                }
                encoder.write_frame(&frame).expect("writes");
            }
            encoder.finish().expect("finishes");
            let kbps = std::fs::metadata(&path).expect("written").len() as f64 * 8.0
                / 1000.0
                / (f64::from(FRAMES) / 30.0);
            assert!(
                (f64::from(KBPS) * 0.7..=f64::from(KBPS) * 1.3).contains(&kbps),
                "{codec:?} CBR at {KBPS} kb/s came out at {kbps:.0} kb/s"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An average-bitrate export, the export sheet's: busy pictures come
    /// out near the target, so the size the sheet promised is the size
    /// written, and calm ones well under it, not padded up to it as CBR
    /// pads.
    #[test]
    fn an_average_export_keeps_near_its_target_and_does_not_pad() {
        let dir =
            std::env::temp_dir().join(format!("concat-media-abr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        const KBPS: u32 = 2_000;
        const FRAMES: u32 = 60;
        let seconds = f64::from(FRAMES) / 30.0;
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let options = EncodeOptions {
                codec,
                preset: "ultrafast".to_owned(),
                rate_mode: RateMode::Average,
                bitrate_kbps: KBPS,
                hardware: false,
                ..EncodeOptions::default()
            };
            let rate_of = |noisy: bool| {
                let path = dir.join(format!("{}-{noisy}.mp4", codec.name()));
                let mut encoder = Encoder::create(&path, 320, 180, FrameRate::THIRTY, &options)
                    .unwrap_or_else(|error| panic!("{codec:?} average opens: {error}"));
                let mut frame = Frame::black(320, 180);
                let mut state = 0x2545_F491_4F6C_DD1D_u64;
                for _ in 0..FRAMES {
                    if noisy {
                        for byte in frame.pixels_mut() {
                            state ^= state << 13;
                            state ^= state >> 7;
                            state ^= state << 17;
                            *byte = state as u8;
                        }
                    }
                    encoder.write_frame(&frame).expect("writes");
                }
                encoder.finish().expect("finishes");
                std::fs::metadata(&path).expect("written").len() as f64 * 8.0 / 1000.0 / seconds
            };
            let busy = rate_of(true);
            assert!(
                (f64::from(KBPS) * 0.6..=f64::from(KBPS) * 1.6).contains(&busy),
                "{codec:?} averaging {KBPS} kb/s came out at {busy:.0} kb/s on noise"
            );
            let calm = rate_of(false);
            assert!(
                calm < f64::from(KBPS) * 0.5,
                "{codec:?} averaging {KBPS} kb/s padded a black picture to {calm:.0} kb/s"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every written frame decodes back, at a frame rate an even number of
    /// frames does not land on a round second at (25 fps, 6 seconds: every
    /// packet but the last infers its duration from the one after it, so a
    /// packet's duration was never set here and the file's own reported
    /// length came up one frame short - which is exactly the gap a strict
    /// reader, not just this crate's own decoder, counts by).
    #[test]
    fn every_written_frame_decodes_back_even_at_a_rate_with_no_last_neighbour() {
        let dir =
            std::env::temp_dir().join(format!("concat-media-encode-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("150-at-25fps.mp4");

        let options = EncodeOptions {
            codec: VideoCodec::H264,
            preset: "ultrafast".to_owned(),
            crf: 16,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            ten_bit: false,
            color_range: ColorRange::Limited,
            hardware: false,
            threads: 0,
            software_only: false,
            avoid_component: None,
        };
        let rate = FrameRate::new(concat_core::time::Rational::new(25, 1));
        const FRAMES: u32 = 150;
        {
            let mut encoder = Encoder::create(&path, 64, 64, rate, &options).expect("encodes");
            let mut frame = Frame::black(64, 64);
            for i in 0..FRAMES {
                frame.fill([(i % 256) as u8, 0, 0, 255]);
                encoder.write_frame(&frame).expect("writes");
            }
            encoder.finish().expect("finishes");
        }

        use crate::decode::{DecodeOptions, Decoder, FrameSource};
        let mut decoder =
            Decoder::open(&path, &DecodeOptions::default()).expect("opens what was just written");
        let mut count = 0;
        while decoder.next_frame().expect("decodes").is_some() {
            count += 1;
        }
        assert_eq!(count, FRAMES, "every encoded frame should decode back");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rec. 709 RGBA to limited-range NV12 on the CPU: the arithmetic the GPU
    /// kernel runs, so an NV12 frame built here stands for one built there.
    fn bt709_limited_nv12(frame: &Frame) -> concat_core::yuv::Nv12 {
        use concat_core::yuv::{Nv12, YuvRange};
        let (width, height) = (frame.width() as usize, frame.height() as usize);
        let code_y = |y: f32| (16.0 + 219.0 * y).clamp(16.0, 235.0);
        let code_c = |c: f32| (128.0 + 224.0 * c).clamp(16.0, 240.0);
        let at = |x: usize, y: usize| {
            let p = &frame.pixels()[(y * width + x) * 4..][..4];
            [
                p[0] as f32 / 255.0,
                p[1] as f32 / 255.0,
                p[2] as f32 / 255.0,
            ]
        };
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let uv = |x: usize, y: usize| {
            let c = at(x, y);
            let yp = luma(c);
            [code_c((c[2] - yp) / 1.8556), code_c((c[0] - yp) / 1.5748)]
        };
        let mut data = vec![0u8; width * height + width * (height / 2)];
        for y in 0..height {
            for x in 0..width {
                data[y * width + x] = code_y(luma(at(x, y))).round() as u8;
            }
        }
        let base = width * height;
        for cy in 0..height / 2 {
            for cx in 0..width / 2 {
                let (x, y) = (cx * 2, cy * 2);
                let s = [uv(x, y), uv(x + 1, y), uv(x, y + 1), uv(x + 1, y + 1)];
                let u = s.iter().map(|v| v[0]).sum::<f32>() * 0.25;
                let v = s.iter().map(|v| v[1]).sum::<f32>() * 0.25;
                let at = base + cy * width + cx * 2;
                data[at] = u.round() as u8;
                data[at + 1] = v.round() as u8;
            }
        }
        Nv12 {
            width: frame.width(),
            height: frame.height(),
            range: YuvRange::Limited,
            y_stride: width,
            uv_stride: width,
            data,
        }
    }

    /// Frames handed over as NV12 come out as the same picture as frames
    /// handed over as RGBA: the planes land where the encoder reads them,
    /// the range and timing are the same, and the only difference is
    /// rounding in the conversion.
    #[test]
    fn an_nv12_frame_encodes_like_the_rgba_frame_it_came_from() {
        use crate::decode::{DecodeOptions, Decoder, FrameSource};
        let dir =
            std::env::temp_dir().join(format!("concat-media-nv12-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let options = EncodeOptions {
            codec: VideoCodec::H264,
            preset: "ultrafast".to_owned(),
            hardware: false,
            ..EncodeOptions::default()
        };
        let mut frame = Frame::black(64, 48);
        for y in 0..48u32 {
            for x in 0..64u32 {
                let at = ((y * 64 + x) * 4) as usize;
                let px = &mut frame.pixels_mut()[at..at + 4];
                px.copy_from_slice(&[(x * 4) as u8, (y * 5) as u8, 128, 255]);
            }
        }
        let nv12 = bt709_limited_nv12(&frame);

        let rgba_path = dir.join("rgba.mp4");
        let mut rgba = Encoder::create(&rgba_path, 64, 48, FrameRate::THIRTY, &options)
            .expect("opens the RGBA file");
        assert!(
            rgba.accepts_nv12(),
            "the test encoder must take NV12 frames for this test to mean anything"
        );
        rgba.write_frame(&frame).expect("writes RGBA");
        rgba.finish().expect("finishes");

        let nv_path = dir.join("nv12.mp4");
        let mut planar = Encoder::create(&nv_path, 64, 48, FrameRate::THIRTY, &options)
            .expect("opens the NV12 file");
        planar.write_nv12(&nv12).expect("writes NV12");
        planar.finish().expect("finishes");

        let first = |path: &std::path::Path| {
            let mut decoder = Decoder::open(path, &DecodeOptions::default()).expect("opens");
            decoder
                .next_frame()
                .expect("decodes")
                .expect("one frame")
                .pixels()
                .to_vec()
        };
        let a = first(&rgba_path);
        let b = first(&nv_path);
        assert_eq!(a.len(), b.len());
        let mut total = 0u64;
        let mut worst = 0u8;
        for (x, y) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
            for channel in 0..3 {
                let d = x[channel].abs_diff(y[channel]);
                total += u64::from(d);
                worst = worst.max(d);
            }
        }
        let mean = total as f64 / (a.len() / 4 * 3) as f64;
        assert!(
            mean < 3.0,
            "mean channel difference {mean:.2}, worst {worst}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_frame_becomes_a_jpeg() {
        let mut frame = Frame::black(32, 32);
        frame.fill([200, 40, 40, 255]);
        let bytes = jpeg(&frame, 4).expect("encodes");
        assert!(bytes.starts_with(&[0xFF, 0xD8]), "a JPEG starts with SOI");
    }

    #[test]
    fn defaults_are_a_playable_h264_file() {
        let options = EncodeOptions::default();
        assert_eq!(options.codec, VideoCodec::H264);
        assert!(!options.ten_bit, "eight-bit H.264 is what plays everywhere");
        assert_eq!(VideoCodec::parse("H.265"), Some(VideoCodec::Hevc));
        assert_eq!(VideoCodec::parse("mpeg2"), None);
        for codec in VideoCodec::ALL {
            assert_eq!(VideoCodec::parse(codec.name()), Some(codec));
        }
    }

    #[test]
    fn presets_and_quality_map_onto_the_other_encoders() {
        assert_eq!(svt_preset("medium"), 6);
        assert_eq!(svt_preset("veryfast"), 10);
        assert_eq!(svt_preset("nonsense"), 6);
        assert_eq!(videotoolbox_quality(16), 65);
        assert_eq!(videotoolbox_quality(26), 43);
        assert_eq!(fourcc(*b"hvc1"), 0x3163_7668);
    }

    /// The tags a file carries, read back through libavformat.
    fn tags_of(
        path: &Path,
    ) -> (
        String,
        u32,
        ffmpeg::color::Primaries,
        ffmpeg::color::TransferCharacteristic,
        ffmpeg::color::Space,
        Pixel,
        ffmpeg::color::Range,
    ) {
        let input = ffmpeg::format::input(path).expect("opens");
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .expect("video");
        let parameters = stream.parameters();
        // SAFETY: the parameters are live for as long as `input` is, and
        // the tag is a plain field.
        let tag = unsafe { (*parameters.as_ptr()).codec_tag };
        let context = ffmpeg::codec::Context::from_parameters(parameters).expect("context");
        let decoder = context.decoder().video().expect("decoder");
        (
            decoder.id().name().to_owned(),
            tag,
            decoder.color_primaries(),
            decoder.color_transfer_characteristic(),
            decoder.color_space(),
            decoder.format(),
            decoder.color_range(),
        )
    }

    /// An encoder steered by a bitrate alone is handed the rate the export
    /// sheet estimates the CRF at: 16 Mb/s for H.264 at 1080p30 and CRF 16,
    /// about a quarter of that at CRF 26, and less again for HEVC.
    #[test]
    fn a_bitrate_steered_encoder_gets_what_the_crf_comes_to() {
        let thirty = ffmpeg::Rational::new(30, 1);
        assert_eq!(
            implied_kbps(VideoCodec::H264, 16, 1920, 1080, thirty),
            16_000
        );
        assert_eq!(
            implied_kbps(VideoCodec::H264, 26, 1920, 1080, thirty),
            4_000
        );
        assert_eq!(
            implied_kbps(VideoCodec::Hevc, 16, 1920, 1080, thirty),
            9_600
        );
        let sixty = ffmpeg::Rational::new(60, 1);
        assert_eq!(
            implied_kbps(VideoCodec::H264, 16, 3840, 2160, sixty),
            128_000
        );
        // A thumbnail-sized file still gets a rate a chip will take.
        assert_eq!(implied_kbps(VideoCodec::H264, 26, 64, 64, thirty), 500);
    }

    /// Each kind of encoder is handed the pictures it reads, and ten bits
    /// only where it takes them.
    /// A phone's encoder that will not open as asked is asked plainly,
    /// then Android's own software one is asked by name; every other
    /// encoder is asked once, as before (#491).
    #[test]
    fn a_phone_encoder_is_asked_again_before_the_export_fails() {
        assert_eq!(
            attempts("h264_mediacodec"),
            [
                Attempt::AsAsked,
                Attempt::Plain,
                Attempt::Component("c2.android.avc.encoder"),
                Attempt::Component("OMX.google.h264.encoder"),
            ]
        );
        assert_eq!(attempts("hevc_mediacodec")[1], Attempt::Plain);
        assert_eq!(attempts("libx264"), [Attempt::AsAsked]);
        assert_eq!(attempts("h264_videotoolbox"), [Attempt::AsAsked]);
        assert_eq!(plain_kbps(1920, 1080), 16_000);
        assert_eq!(plain_kbps(1080, 1920), 16_000, "upright is the same size");
        assert_eq!(plain_kbps(3840, 2160), 32_000);
    }

    /// An export going again on the CPU after a phone's chip stopped part
    /// way through asks Android's own software components only, never the
    /// chip again; on a desktop, the software encoders only (#491).
    #[test]
    fn a_stalled_chip_is_passed_over_for_the_cpu() {
        let cpu = EncodeOptions {
            software_only: true,
            ..EncodeOptions::default()
        };
        let asked = |name: &'static str, options: &EncodeOptions| -> Vec<Attempt> {
            allowed_attempts(name, options).collect()
        };
        assert_eq!(
            asked("h264_mediacodec", &cpu),
            [
                Attempt::Component("c2.android.avc.encoder"),
                Attempt::Component("OMX.google.h264.encoder"),
            ]
        );
        assert_eq!(
            asked("hevc_mediacodec", &cpu),
            [Attempt::Component("c2.android.hevc.encoder")]
        );
        assert_eq!(asked("libx264", &cpu), [Attempt::AsAsked]);
        assert_eq!(asked("libsvtav1", &cpu), [Attempt::AsAsked]);
        for hardware in ["hevc_nvenc", "h264_videotoolbox", "av1_qsv", "h264_mf"] {
            assert!(asked(hardware, &cpu).is_empty(), "{hardware} is hardware");
        }
        // Not asked for, every way is tried, as before.
        let mut every = EncodeOptions::default();
        assert_eq!(
            asked("h264_mediacodec", &every),
            attempts("h264_mediacodec")
        );
        every.hardware = false;
        assert_eq!(asked("hevc_nvenc", &every), [Attempt::AsAsked]);
        // A component the last try went quiet on is not asked again, the
        // others still are.
        let past = EncodeOptions {
            software_only: true,
            avoid_component: Some("c2.android.avc.encoder".to_owned()),
            ..EncodeOptions::default()
        };
        assert_eq!(
            asked("h264_mediacodec", &past),
            [Attempt::Component("OMX.google.h264.encoder")]
        );
        let past_both = EncodeOptions {
            software_only: true,
            avoid_component: Some("OMX.google.h264.encoder".to_owned()),
            ..EncodeOptions::default()
        };
        assert_eq!(
            asked("h264_mediacodec", &past_both),
            [Attempt::Component("c2.android.avc.encoder")]
        );
        // An avoided name nothing opens as leaves every software way.
        let past_none = EncodeOptions {
            software_only: true,
            avoid_component: Some("c2.android.hevc.encoder".to_owned()),
            ..EncodeOptions::default()
        };
        assert_eq!(
            asked("h264_mediacodec", &past_none),
            [
                Attempt::Component("c2.android.avc.encoder"),
                Attempt::Component("OMX.google.h264.encoder"),
            ]
        );
        // What each way comes to: the chip, or the CPU.
        assert!(!Attempt::AsAsked.in_software("h264_mediacodec"));
        assert!(!Attempt::Plain.in_software("h264_mediacodec"));
        assert!(Attempt::Component("c2.android.avc.encoder").in_software("h264_mediacodec"));
        assert!(Attempt::AsAsked.in_software("libx265"));
    }

    /// Only the hardware stopping is one an export goes again for: the CPU
    /// stopping, or anything else failing, would fail again.
    #[test]
    fn a_hardware_stall_is_told_apart() {
        let stall = |hardware| Error::Stalled {
            operation: "encode",
            path: PathBuf::from("out.mp4"),
            detail: "the encoder took no frame for 10 seconds".to_owned(),
            hardware,
        };
        assert!(stall(true).stalled_on_hardware());
        assert!(!stall(false).stalled_on_hardware());
        assert!(stall(false).stalled_on_software());
        assert!(!stall(true).stalled_on_software());
        let other = Error::Ffi {
            operation: "encode",
            path: PathBuf::from("out.mp4"),
            detail: "Generic error in an external library".to_owned(),
        };
        assert!(!other.stalled_on_hardware());
        assert!(!other.stalled_on_software());
        // Said as every other failure to encode is, so the words a person
        // reads are the same ones they reported.
        assert_eq!(
            stall(true).to_string(),
            "encode failed for out.mp4: the encoder took no frame for 10 seconds"
        );
    }

    /// Asked for the CPU alone, an export opens on a software encoder and
    /// says so, and still writes a file.
    #[test]
    fn a_software_only_encoder_opens_on_the_cpu() {
        let dir =
            std::env::temp_dir().join(format!("concat-media-cpu-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("cpu.mp4");
        let options = EncodeOptions {
            preset: "ultrafast".to_owned(),
            software_only: true,
            ..EncodeOptions::default()
        };
        let mut encoder = Encoder::create(&path, 64, 64, FrameRate::THIRTY, &options)
            .expect("a software H.264 encoder is linked");
        assert!(!encoder.on_hardware(), "{}", encoder.encoder_name());
        assert_eq!(Family::of(encoder.encoder_name()), Family::Software);
        assert_eq!(encoder.converted.format(), Pixel::YUV420P);
        assert_eq!(encoder.converted.width(), 64);
        assert_eq!(encoder.converted.height(), 64);
        for _ in 0..5 {
            encoder.write_frame(&Frame::black(64, 64)).expect("writes");
        }
        encoder.finish().expect("finishes");
        assert!(std::fs::metadata(&path).expect("written").len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_encoder_family_takes_its_own_pictures() {
        assert_eq!(Family::of("libx264").pixel_format(false), Pixel::YUV420P);
        assert_eq!(Family::of("libx265").pixel_format(true), Pixel::YUV420P10LE);
        assert_eq!(
            Family::of("hevc_videotoolbox").pixel_format(true),
            Pixel::P010LE
        );
        assert_eq!(
            Family::of("h264_mediacodec").pixel_format(false),
            Pixel::NV12
        );
        assert!(Family::of("h264_mediacodec").steered_by_bitrate());
        assert!(!Family::of("libx264").steered_by_bitrate());
        assert!(takes_ten_bits("libx265") && takes_ten_bits("hevc_videotoolbox"));
        for eight in [
            "h264_videotoolbox",
            "hevc_mediacodec",
            "h264_mediacodec",
            "hevc_mf",
            "h264_nvenc",
            "h264_amf",
            "av1_amf",
        ] {
            assert!(!takes_ten_bits(eight), "{eight}");
        }
        assert!(takes_ten_bits("hevc_nvenc") && takes_ten_bits("av1_qsv"));
        assert!(takes_ten_bits("hevc_amf"));
        for gpu in ["h264_nvenc", "hevc_qsv", "av1_amf"] {
            assert!(Family::of(gpu).hardware(), "{gpu}");
            assert_eq!(Family::of(gpu).pixel_format(false), Pixel::NV12, "{gpu}");
            assert!(!Family::of(gpu).steered_by_bitrate(), "{gpu}");
        }
    }

    /// Every codec has an encoder listed for every platform but AV1 on
    /// iOS, and a phone lists its hardware alone, whatever `hardware` says:
    /// its FFmpeg has nothing else.
    #[test]
    fn a_phone_is_asked_for_its_own_hardware() {
        for codec in VideoCodec::ALL {
            for hardware in [false, true] {
                let names = codec.encoders(hardware);
                // No hardware anywhere takes an alpha layer: those are the
                // CPU's on a phone too.
                if codec.keeps_alpha() {
                    assert!(
                        names.iter().all(|name| !Family::of(name).hardware()),
                        "{codec:?}"
                    );
                    assert!(!names.is_empty(), "{codec:?}");
                } else if cfg!(target_os = "android") {
                    assert!(names.iter().all(|name| name.ends_with("_mediacodec")));
                } else if cfg!(target_os = "ios") {
                    assert!(names.iter().all(|name| name.ends_with("_videotoolbox")));
                } else {
                    assert!(!names.is_empty(), "{codec:?}");
                }
            }
            // A desktop has a software encoder behind any hardware one, so
            // what is linked is what can be encoded.
            if !cfg!(any(target_os = "android", target_os = "ios")) {
                assert_eq!(codec.encodable(), codec.available(), "{codec:?}");
            }
        }
    }

    /// The export sheet's first question opens nothing while a software
    /// encoder is linked, wherever it sits in the list: on Linux the HEVC
    /// list with hardware leads with NVENC, and opening that to answer
    /// crashed in libcuda before the window showed (#309).
    #[test]
    fn a_linked_software_encoder_answers_without_opening_hardware() {
        let mut asked = Vec::new();
        let names = ["hevc_nvenc", "hevc_qsv", "hevc_amf", "libx265"].into_iter();
        assert!(encodable_among(names, |name| {
            asked.push(name);
            false
        }));
        assert!(asked.is_empty(), "opened {asked:?}");

        // A phone has only its system's encoders, and they are asked.
        let mut asked = Vec::new();
        assert!(!encodable_among(["av1_mediacodec"].into_iter(), |name| {
            asked.push(name);
            false
        }));
        assert_eq!(asked, ["av1_mediacodec"]);

        // A vendor's is taken as linked, never opened, even with nothing
        // behind it.
        assert!(encodable_among(["hevc_nvenc"].into_iter(), |name| panic!(
            "opened {name}"
        )));
    }

    /// The label opens no vendor's encoder: an NVENC an export has not
    /// opened is not counted, one it has is, and the walk stops at
    /// software as the export would.
    #[test]
    fn the_hardware_label_opens_no_vendor_driver() {
        let names = || ["hevc_nvenc", "hevc_qsv", "libx265"].into_iter();
        let never = |name: &'static str| -> bool { panic!("opened {name}") };
        assert!(!leads_with_hardware(names(), |_| None, never));
        assert!(leads_with_hardware(
            names(),
            |name| (name == "hevc_qsv").then_some(true),
            never
        ));
        assert!(!leads_with_hardware(
            ["libx265", "hevc_nvenc"].into_iter(),
            |_| Some(true),
            never
        ));
        // A system encoder is still asked.
        assert!(leads_with_hardware(
            ["hevc_videotoolbox", "libx265"].into_iter(),
            |_| None,
            |name| name == "hevc_videotoolbox"
        ));
    }

    /// `CONCAT_HARDWARE_ENCODE=0` leaves a desktop the CPU's encoders, and
    /// a `CUDA_VISIBLE_DEVICES` that hides every device takes NVENC alone
    /// out.
    #[test]
    fn the_environment_switches_hardware_encoders_off() {
        fn env<'a>(
            pairs: &'a [(&'a str, &'a str)],
        ) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'a {
            move |key| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| std::ffi::OsString::from(value))
            }
        }
        let desktop = !cfg!(any(target_os = "android", target_os = "ios"));
        assert!(switched_on("hevc_nvenc", env(&[])));
        assert!(switched_on(
            "libx265",
            env(&[("CONCAT_HARDWARE_ENCODE", "0")])
        ));
        assert_eq!(
            switched_on("hevc_qsv", env(&[("CONCAT_HARDWARE_ENCODE", "0")])),
            !desktop
        );
        assert!(switched_on(
            "hevc_qsv",
            env(&[("CONCAT_HARDWARE_ENCODE", "1")])
        ));
        for hidden in ["", "-1", " -1,0"] {
            let vars = [("CUDA_VISIBLE_DEVICES", hidden)];
            assert_eq!(switched_on("av1_nvenc", env(&vars)), !desktop, "{hidden:?}");
            assert!(switched_on("av1_qsv", env(&vars)), "{hidden:?}");
        }
        assert!(switched_on(
            "av1_nvenc",
            env(&[("CUDA_VISIBLE_DEVICES", "0")])
        ));
    }

    /// On a Mac, the fallback H.264 encoder for an FFmpeg without x264
    /// opens with the settings it is handed, and the iPhone's H.264 is the
    /// same encoder.
    #[test]
    fn the_hardware_h264_encoder_opens() {
        ffi::init();
        let Some(codec) = encoder::find_by_name("h264_videotoolbox") else {
            eprintln!("h264_videotoolbox not in the linked FFmpeg; skipped");
            return;
        };
        let path = std::env::temp_dir().join("concat-encode-h264-videotoolbox.mp4");
        let tags = (
            ffmpeg::color::Primaries::BT709,
            ffmpeg::color::TransferCharacteristic::BT709,
            ffmpeg::color::Space::BT709,
        );
        let options = EncodeOptions {
            codec: VideoCodec::H264,
            crf: 20,
            ..EncodeOptions::default()
        };
        let (_, format) = open_video(
            "h264_videotoolbox",
            codec,
            &path,
            (1280, 720),
            ffmpeg::Rational::new(30, 1),
            &options,
            tags,
            None,
            true,
            Attempt::AsAsked,
        )
        .expect("opens");
        assert_eq!(format, Pixel::NV12);
    }

    /// On a Radeon, ten-bit HEVC is AMF's, and its file says Main 10 - the
    /// profile a hardware decoder checks before it takes ten-bit samples.
    #[test]
    fn the_amd_hevc_encoder_writes_main_ten() {
        let path = std::env::temp_dir().join("concat-encode-hevc-amf.mp4");
        let options = EncodeOptions {
            codec: VideoCodec::Hevc,
            crf: 20,
            ten_bit: true,
            hardware: true,
            ..EncodeOptions::default()
        };
        let mut encoder =
            Encoder::create(&path, 1280, 720, FrameRate::THIRTY, &options).expect("creates");
        if encoder.encoder_name() != "hevc_amf" {
            eprintln!("{} chosen, not AMF; skipped", encoder.encoder_name());
            let _ = std::fs::remove_file(&path);
            return;
        }
        let frame = Frame::black(1280, 720);
        for _ in 0..4 {
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");
        drop(encoder);

        let input = ffmpeg::format::input(&path).expect("opens");
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .expect("video");
        // SAFETY: the parameters are live for as long as `input` is, and
        // the profile is a plain field.
        let profile = unsafe { (*stream.parameters().as_ptr()).profile };
        drop(input);
        let (_, _, _, _, _, format, _) = tags_of(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(format, Pixel::YUV420P10LE);
        assert_eq!(profile, ffmpeg::sys::AV_PROFILE_HEVC_MAIN_10);
    }

    /// Every codec the linked FFmpeg has, at eight and ten bits, makes a
    /// file that says what it is: the codec, BT.709 all the way through,
    /// the bit depth asked for, and `hvc1` on HEVC.
    #[test]
    fn every_available_codec_writes_a_tagged_file() {
        // The alpha codecs have their own test below, in their own
        // containers.
        for codec in VideoCodec::ALL
            .into_iter()
            .filter(|codec| !codec.keeps_alpha())
        {
            if !codec.available() {
                eprintln!("{} not in the linked FFmpeg; skipped", codec.label());
                continue;
            }
            for ten_bit in [false, true] {
                let path = std::env::temp_dir().join(format!(
                    "concat-encode-{}-{}.mp4",
                    codec.name(),
                    ten_bit
                ));
                let options = EncodeOptions {
                    codec,
                    preset: "ultrafast".to_owned(),
                    crf: 24,
                    rate_mode: RateMode::Vbr,
                    bitrate_kbps: 0,
                    ten_bit,
                    color_range: ColorRange::Limited,
                    hardware: true,
                    threads: 0,
                    software_only: false,
                    avoid_component: None,
                };
                let mut encoder = Encoder::create(&path, 64, 64, FrameRate::THIRTY, &options)
                    .unwrap_or_else(|error| panic!("{} {ten_bit}: {error}", codec.label()));
                let mut frame = Frame::black(64, 64);
                frame.fill([200, 40, 40, 255]);
                for _ in 0..4 {
                    encoder.write_frame(&frame).expect("writes");
                }
                encoder.finish().expect("finishes");

                let (name, tag, primaries, transfer, space, format, range) = tags_of(&path);
                let _ = std::fs::remove_file(&path);
                assert_eq!(name, codec.name(), "the stream's codec");
                assert_eq!(primaries, ffmpeg::color::Primaries::BT709);
                assert_eq!(transfer, ffmpeg::color::TransferCharacteristic::BT709);
                assert_eq!(space, ffmpeg::color::Space::BT709);
                assert_eq!(range, ffmpeg::color::Range::MPEG, "video range by default");
                let deep = matches!(format, Pixel::YUV420P10LE | Pixel::P010LE);
                assert_eq!(deep, ten_bit, "{} bit depth ({format:?})", codec.label());
                if codec == VideoCodec::Hevc {
                    assert_eq!(tag, fourcc(*b"hvc1"), "HEVC in MP4 is tagged hvc1");
                }
            }
        }
    }

    /// An HDR file is what it says it is: ten bits, BT.2020 with HLG or PQ,
    /// written from deep frames whose levels come back as they went in -
    /// HLG's reference white at 75 % of the signal, PQ's at 58 % - and an
    /// eight-bit frame is refused. A PQ file names its mastering display
    /// and the light it holds in the container; H.264 is refused outright.
    #[test]
    fn an_hdr_file_is_tagged_and_keeps_its_levels() {
        use crate::decode::{DecodeOptions, Decoder, FrameSource};
        let options = |codec| EncodeOptions {
            codec,
            preset: "ultrafast".to_owned(),
            crf: 16,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            ten_bit: false,
            color_range: ColorRange::Limited,
            hardware: true,
            threads: 0,
            software_only: false,
            avoid_component: None,
        };
        let refused = std::env::temp_dir().join("concat-encode-hdr-h264.mp4");
        assert!(
            Encoder::create_hdr(
                &refused,
                64,
                64,
                FrameRate::THIRTY,
                &options(VideoCodec::H264),
                Signal::Hlg
            )
            .is_err()
        );
        for codec in [VideoCodec::Hevc, VideoCodec::Av1] {
            if !codec.available() {
                eprintln!("{} not in the linked FFmpeg; skipped", codec.label());
                continue;
            }
            for (signal, level) in [(Signal::Hlg, 0.75f64), (Signal::Pq, 0.58)] {
                let path = std::env::temp_dir()
                    .join(format!("concat-encode-hdr-{}-{signal:?}.mp4", codec.name()));
                let mut encoder =
                    Encoder::create_hdr(&path, 64, 64, FrameRate::THIRTY, &options(codec), signal)
                        .unwrap_or_else(|error| panic!("{} {signal:?}: {error}", codec.label()));
                let value = (level * 65_535.0).round() as u16;
                let pixel: Vec<u8> = [value, value, value, u16::MAX]
                    .iter()
                    .flat_map(|channel| channel.to_le_bytes())
                    .collect();
                let frame = Frame::from_rgba64(64, 64, pixel.repeat(64 * 64), signal)
                    .expect("a deep frame");
                for _ in 0..4 {
                    encoder.write_frame(&frame).expect("writes");
                }
                assert!(
                    encoder.write_frame(&Frame::black(64, 64)).is_err(),
                    "an HDR file takes deep frames only"
                );
                encoder.finish().expect("finishes");

                let (_, _, primaries, transfer, space, format, _) = tags_of(&path);
                assert_eq!(primaries, ffmpeg::color::Primaries::BT2020);
                assert_eq!(
                    transfer,
                    match signal {
                        Signal::Hlg => ffmpeg::color::TransferCharacteristic::ARIB_STD_B67,
                        _ => ffmpeg::color::TransferCharacteristic::SMPTE2084,
                    }
                );
                assert_eq!(space, ffmpeg::color::Space::BT2020NCL);
                assert!(
                    matches!(format, Pixel::YUV420P10LE | Pixel::P010LE),
                    "{format:?}"
                );

                let mut decoder = Decoder::open(&path, &DecodeOptions::default().deep(true))
                    .expect("opens what was just written");
                let back = decoder.next_frame().expect("decodes").expect("a frame");
                assert_eq!(back.signal(), signal);
                assert_eq!(back.depth(), Depth::Sixteen);
                let got =
                    f64::from(u16::from_le_bytes([back.pixels()[0], back.pixels()[1]])) / 65_535.0;
                assert!(
                    (got - level).abs() < 0.01,
                    "{} {signal:?}: {level} came back {got}",
                    codec.label()
                );

                if signal == Signal::Pq {
                    let input = ffmpeg::format::input(&path).expect("opens");
                    let stream = input.stream(0).expect("a stream");
                    // SAFETY: the parameters live as long as `input`; the
                    // side data is read, not kept.
                    unsafe {
                        let parameters = stream.parameters().as_ptr();
                        let found = |kind| {
                            ffmpeg::sys::av_packet_side_data_get(
                                (*parameters).coded_side_data,
                                (*parameters).nb_coded_side_data,
                                kind,
                            )
                        };
                        let display =
                            found(ffmpeg::sys::AVPacketSideDataType::MASTERING_DISPLAY_METADATA);
                        assert!(
                            !display.is_null(),
                            "{}: the mastering display",
                            codec.label()
                        );
                        let light = found(ffmpeg::sys::AVPacketSideDataType::CONTENT_LIGHT_LEVEL);
                        assert!(!light.is_null(), "{}: the light level", codec.label());
                        let light = &*(*light).data.cast::<ContentLight>();
                        assert!(
                            (190..=215).contains(&light.max_cll),
                            "MaxCLL of a 203-nit grey: {}",
                            light.max_cll
                        );
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// A file written full range says so, and its levels come back as
    /// they went in - as do a video-range file's. The decoder reads the
    /// tag the encoder wrote, so a black that comes back black in both
    /// is a conversion that matched its tag in both.
    /// https://github.com/jub0t/Concat/issues/103
    #[test]
    fn each_range_is_tagged_and_keeps_its_levels() {
        use crate::decode::{DecodeOptions, Decoder, FrameSource};
        const GREYS: [u8; 4] = [0, 64, 128, 255];
        for range in ColorRange::ALL {
            let path =
                std::env::temp_dir().join(format!("concat-encode-range-{}.mp4", range.name()));
            let options = EncodeOptions {
                preset: "ultrafast".to_owned(),
                // Near-lossless, so a level is a level and not a quantiser's
                // guess at one; software, so the numbers are swscale's own.
                crf: 1,
                color_range: range,
                hardware: false,
                ..EncodeOptions::default()
            };
            let mut encoder = Encoder::create(&path, 64, 64, FrameRate::THIRTY, &options)
                .expect("the linked FFmpeg encodes h264");
            for grey in GREYS {
                let mut frame = Frame::black(64, 64);
                frame.fill([grey, grey, grey, 255]);
                for _ in 0..3 {
                    encoder.write_frame(&frame).expect("writes");
                }
            }
            encoder.finish().expect("finishes");

            let (.., tagged) = tags_of(&path);
            assert_eq!(
                tagged,
                range.as_ffmpeg(),
                "{}: the file says its range",
                range.name()
            );

            let mut decoder =
                Decoder::open(&path, &DecodeOptions::default().in_software()).expect("opens");
            let mut frames = Vec::new();
            while let Some(frame) = decoder.next_frame().expect("decodes") {
                frames.push(frame);
            }
            let _ = std::fs::remove_file(&path);
            assert_eq!(
                frames.len(),
                GREYS.len() * 3,
                "{}: every frame",
                range.name()
            );
            for (index, grey) in GREYS.iter().enumerate() {
                let [r, g, b, _] = frames[index * 3 + 1].pixel(32, 32).expect("inside");
                for channel in [r, g, b] {
                    assert!(
                        channel.abs_diff(*grey) <= 4,
                        "{}: grey {grey} came back as {channel}",
                        range.name()
                    );
                }
            }
        }
    }

    #[test]
    fn a_wrong_sized_frame_is_rejected() {
        let path = std::env::temp_dir().join("concat-encode-size-test.mp4");
        let mut encoder =
            Encoder::create(&path, 64, 64, FrameRate::THIRTY, &EncodeOptions::default())
                .expect("the linked FFmpeg encodes h264");

        let wrong = Frame::black(32, 32);
        assert!(matches!(
            encoder.write_frame(&wrong),
            Err(Error::FrameSizeMismatch { got_width: 32, .. })
        ));
        encoder.write_frame(&Frame::black(64, 64)).expect("writes");
        encoder.finish().expect("finishes");
        assert!(std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 0));
        let _ = std::fs::remove_file(&path);
    }

    /// The alpha codecs say what they are and where they go, and settle
    /// what they cannot do rather than refusing it: ProRes is ten bits and
    /// video range, VP9 with alpha eight bits.
    #[test]
    fn the_alpha_codecs_name_their_containers() {
        for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
            assert!(!codec.keeps_alpha());
            assert_eq!(codec.container(), "mp4");
            assert!(codec.rate_controlled());
        }
        assert!(VideoCodec::ProRes4444.keeps_alpha());
        assert_eq!(VideoCodec::ProRes4444.container(), "mov");
        assert!(!VideoCodec::ProRes4444.rate_controlled());
        assert!(VideoCodec::Vp9Alpha.keeps_alpha());
        assert_eq!(VideoCodec::Vp9Alpha.container(), "webm");
        assert_eq!(
            VideoCodec::parse("ProRes 4444"),
            Some(VideoCodec::ProRes4444)
        );
        assert_eq!(VideoCodec::parse("vp9_alpha"), Some(VideoCodec::Vp9Alpha));
        assert_eq!(VideoCodec::parse("vp9"), None, "plain VP9 is not this");
        assert!(!VideoCodec::Vp9Alpha.ten_bit_available());

        let asked = EncodeOptions {
            ten_bit: true,
            color_range: ColorRange::Full,
            ..EncodeOptions::default()
        };
        let prores = settled(&EncodeOptions {
            codec: VideoCodec::ProRes4444,
            ten_bit: false,
            ..asked.clone()
        });
        assert!(prores.ten_bit);
        assert_eq!(prores.color_range, ColorRange::Limited);
        let vp9 = settled(&EncodeOptions {
            codec: VideoCodec::Vp9Alpha,
            ..asked.clone()
        });
        assert!(!vp9.ten_bit);
        assert_eq!(vp9.color_range, ColorRange::Full);
        let h264 = settled(&asked);
        assert!(h264.ten_bit, "the ordinary codecs are left as asked");
        assert_eq!(h264.color_range, ColorRange::Full);
    }

    /// Three bands, opaque red, half-transparent green and clear, written
    /// in each alpha codec and read back: the alpha survives, and so does
    /// the colour where there is some to see. The decoder's side is the
    /// import of a Concat overlay back into a project - ProRes' alpha comes
    /// through its own decoder, VP9's through libvpx (#429). A codec whose
    /// encoder this FFmpeg does not link is skipped.
    #[test]
    fn an_alpha_codec_keeps_the_frames_alpha() {
        use crate::decode::{DecodeOptions, Decoder, FrameSource};
        const RED: [u8; 4] = [200, 40, 40, 255];
        const GREEN: [u8; 4] = [40, 200, 40, 128];
        const CLEAR: [u8; 4] = [0, 0, 0, 0];
        let mut frame = Frame::transparent(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let colour = match x {
                    0..32 => RED,
                    32..48 => GREEN,
                    _ => CLEAR,
                };
                frame.set_pixel(x, y, colour);
            }
        }
        for codec in [VideoCodec::ProRes4444, VideoCodec::Vp9Alpha] {
            if !codec.available() {
                eprintln!("{} not in the linked FFmpeg; skipped", codec.label());
                continue;
            }
            assert!(
                codec.encodable(),
                "{} is linked and on the CPU",
                codec.label()
            );
            let path = std::env::temp_dir().join(format!(
                "concat-encode-alpha-{}-{}.{}",
                codec.name(),
                std::process::id(),
                codec.container()
            ));
            let options = EncodeOptions {
                codec,
                preset: "ultrafast".to_owned(),
                crf: 18,
                // Asked for ten bits, which VP9 with alpha settles to eight
                // rather than refusing.
                ten_bit: true,
                hardware: false,
                ..EncodeOptions::default()
            };
            let mut encoder = Encoder::create(&path, 64, 64, FrameRate::THIRTY, &options)
                .unwrap_or_else(|error| panic!("{}: {error}", codec.label()));
            assert!(!encoder.on_hardware());
            for _ in 0..6 {
                encoder.write_frame(&frame).expect("writes");
            }
            encoder.finish().expect("finishes");

            {
                let input = ffmpeg::format::input(&path).expect("opens");
                let stream = input
                    .streams()
                    .best(ffmpeg::media::Type::Video)
                    .expect("video");
                let parameters = stream.parameters();
                // SAFETY: the parameters are live for as long as `input`
                // is, and the profile and tag are plain fields.
                let (profile, tag) = unsafe {
                    (
                        (*parameters.as_ptr()).profile,
                        (*parameters.as_ptr()).codec_tag,
                    )
                };
                match codec {
                    VideoCodec::ProRes4444 => {
                        assert_eq!(parameters.id(), ffmpeg::codec::Id::PRORES);
                        assert_eq!(profile, ffmpeg::sys::AV_PROFILE_PRORES_4444, "4444");
                        assert_eq!(tag, fourcc(*b"ap4h"), "a QuickTime ProRes 4444");
                    }
                    _ => {
                        assert_eq!(parameters.id(), ffmpeg::codec::Id::VP9);
                        assert_eq!(
                            stream.metadata().get("alpha_mode"),
                            Some("1"),
                            "the track says it has an alpha layer"
                        );
                    }
                }
            }

            let mut decoder =
                Decoder::open(&path, &DecodeOptions::default().in_software()).expect("opens");
            let mut frames = Vec::new();
            while let Some(frame) = decoder.next_frame().expect("decodes") {
                frames.push(frame);
            }
            let _ = std::fs::remove_file(&path);
            assert_eq!(frames.len(), 6, "{}: every frame", codec.label());
            let back = &frames[3];
            let near = |at: (u32, u32), want: [u8; 4], alpha: u8, colour: u8| {
                let got = back.pixel(at.0, at.1).expect("inside");
                assert!(
                    got[3].abs_diff(want[3]) <= alpha,
                    "{}: alpha {} at {at:?} came back as {}",
                    codec.label(),
                    want[3],
                    got[3]
                );
                if want[3] > 0 {
                    for channel in 0..3 {
                        assert!(
                            got[channel].abs_diff(want[channel]) <= colour,
                            "{}: {want:?} at {at:?} came back as {got:?}",
                            codec.label()
                        );
                    }
                }
            };
            near((12, 32), RED, 2, 10);
            near((40, 32), GREEN, 6, 12);
            near((58, 32), CLEAR, 4, 0);
        }
    }

    /// HDR is refused in an alpha codec, which is written SDR alone.
    #[test]
    fn an_alpha_codec_is_not_written_hdr() {
        for codec in [VideoCodec::ProRes4444, VideoCodec::Vp9Alpha] {
            let path = std::env::temp_dir().join(format!(
                "concat-encode-alpha-hdr-{}.{}",
                codec.name(),
                codec.container()
            ));
            let options = EncodeOptions {
                codec,
                ..EncodeOptions::default()
            };
            let result =
                Encoder::create_hdr(&path, 64, 64, FrameRate::THIRTY, &options, Signal::Pq);
            assert!(result.is_err(), "{}", codec.label());
            assert!(!path.exists());
        }
    }
