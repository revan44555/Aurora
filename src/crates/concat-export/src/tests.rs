// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    #[test]
    fn export_canvas_helpers_keep_the_shared_opaque_black_contract() {
        assert_eq!(opaque_black(), concat_project::model::OPAQUE_BLACK);
        assert_eq!(over_black([255, 128, 64, 128]), [128, 64, 32, 255]);
        assert_eq!(over_black([255, 128, 64, 0]), [0, 0, 0, 255]);
        assert_eq!(over_black([1, 2, 3, 255]), [1, 2, 3, 255]);
    }

    /// A treatment on track 1 runs over what track 0 drew and not over what
    /// track 2 draws on top of it, and its strength blends the result back.
    #[test]
    fn a_treatment_covers_the_stack_beneath_its_track_only() {
        fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Frame {
            let mut frame = Frame::black(width, height);
            for pixel in frame.pixels_mut().chunks_exact_mut(4) {
                pixel.copy_from_slice(&rgba);
            }
            frame
        }
        // Red fills the frame on track 0; a small blue square sits on
        // track 2 at the top-left.
        let red = solid(8, 8, [255, 0, 0, 255]);
        let blue = solid(2, 2, [0, 0, 255, 255]);
        let stack = |time: Rational| {
            let ground = ground_layer(red.clone());
            let mut top = PlannedLayer::picture(
                concat_render::detached_clip(),
                std::sync::Arc::new(blue.clone()),
            );
            top.track = 2;
            // Centred at (4, 4) by the fit; three pixels up and left puts
            // it in the corner.
            top.transform = Transform {
                offset_x: -3.0 / 8.0,
                offset_y: -3.0 / 8.0,
                ..Transform::default()
            };
            FramePlan {
                time,
                width: 8,
                height: 8,
                canvas: [0, 0, 0, 255],
                layers: vec![ground, top],
                treatments: Vec::new(),
                output: concat_core::frame::Signal::Sdr,
            }
        };
        let mono = Treatment {
            start: Rational::ZERO,
            end: Rational::from_int(10),
            track: 1,
            effects: vec![AppliedFilter::new("concat.mono")],
            strength: 1.0,
            ramp_in: 0.0,
            ramp_out: 0.0,
        };
        let Some(mut compositor) = WgpuCompositor::new() else {
            return; // no renderer here
        };
        let out = composite_treated(
            &mut compositor,
            &stack(Rational::from_int(1)),
            std::slice::from_ref(&mono),
            &[],
        );
        // Red through Mono is grey where nothing sits on top...
        let grey = at_of(&out, 7, 7);
        assert!(
            grey[0].abs_diff(grey[1]) <= 3 && grey[1].abs_diff(grey[2]) <= 3 && grey[0] < 200,
            "{grey:?}"
        );
        // ...and the blue square above the treatment is untouched.
        assert_eq!(at_of(&out, 0, 0), [0, 0, 255]);

        // At half strength the ground is between red and that grey.
        let half = Treatment {
            strength: 0.5,
            ..mono.clone()
        };
        let out = composite_treated(&mut compositor, &stack(Rational::from_int(1)), &[half], &[]);
        let pixel = at_of(&out, 7, 7);
        assert!(
            pixel[0] > pixel[1] + 60 && pixel[1] > grey[1] / 4 && pixel[0] < 255,
            "{pixel:?}"
        );

        // Outside its span the treatment does nothing.
        let out = composite_treated(
            &mut compositor,
            &stack(Rational::from_int(20)),
            &[mono],
            &[],
        );
        assert_eq!(at_of(&out, 7, 7), [255, 0, 0]);
        fn at_of(frame: &Frame, x: usize, y: usize) -> [u8; 3] {
            let p = &frame.pixels()[(y * 8 + x) * 4..(y * 8 + x) * 4 + 3];
            [p[0], p[1], p[2]]
        }
    }

    /// A filter layer over a cut with a packaged transition grades the
    /// transition, not a dissolve in its place: Push under a Mono layer is
    /// Push in grey. Before, any live adjustment layer sent the frame down
    /// the dissolve fallback, and every transition under a filter looked
    /// like the default fade. Skips without a GPU.
    #[test]
    fn a_filter_layer_over_a_transition_grades_the_transition() {
        let solid = |rgba: [u8; 4]| {
            let mut frame = Frame::black(16, 8);
            for pixel in frame.pixels_mut().chunks_exact_mut(4) {
                pixel.copy_from_slice(&rgba);
            }
            frame
        };
        let time = Rational::from_int(1);
        // Red going out on lane 0, white coming in on lane 2 halfway
        // through its dissolve ramp, as the resolved cut leaves them. White
        // stays white through Mono and red does not, so the graded push
        // keeps two sides where a graded dissolve would have one.
        let plan = || {
            let mut incoming = PlannedLayer::picture(
                concat_render::detached_clip(),
                std::sync::Arc::new(solid([255, 255, 255, 255])),
            );
            incoming.track = 2;
            incoming.opacity = 0.5;
            FramePlan {
                time,
                width: 16,
                height: 8,
                canvas: [0, 0, 0, 255],
                layers: vec![ground_layer(solid([255, 0, 0, 255])), incoming],
                treatments: Vec::new(),
                output: concat_core::frame::Signal::Sdr,
            }
        };
        let span = TransitionSpan {
            start: Rational::ZERO,
            end: Rational::from_int(2),
            to_track: 2,
            id: "concat.push".to_owned(),
            params: BTreeMap::new(),
        };
        let mono = Treatment {
            start: Rational::ZERO,
            end: Rational::from_int(10),
            track: 3,
            effects: vec![AppliedFilter::new("concat.mono")],
            strength: 1.0,
            ramp_in: 0.0,
            ramp_out: 0.0,
        };
        let Some(mut gpu) = WgpuCompositor::new() else {
            return; // no renderer here
        };
        let pushed = composite_treated(&mut gpu, &plan(), &[], std::slice::from_ref(&span));
        let graded = composite_treated(
            &mut gpu,
            &plan(),
            std::slice::from_ref(&mono),
            std::slice::from_ref(&span),
        );
        let at = |frame: &Frame, x: usize| {
            let p = &frame.pixels()[(4 * 16 + x) * 4..(4 * 16 + x) * 4 + 3];
            [p[0], p[1], p[2]]
        };
        // Halfway through a push the two sides are the two pictures, not
        // one mix of them; graded, each side is its own grey.
        let (left, right) = (at(&pushed, 1), at(&pushed, 14));
        assert_ne!(left, right, "the push drew: {left:?} {right:?}");
        let (left, right) = (at(&graded, 1), at(&graded, 14));
        for pixel in [left, right] {
            assert!(
                pixel[0].abs_diff(pixel[1]) <= 3 && pixel[1].abs_diff(pixel[2]) <= 3,
                "graded grey: {pixel:?}"
            );
        }
        assert!(
            left[0].abs_diff(right[0]) > 20,
            "still a push under the grade, not a dissolve: {left:?} {right:?}"
        );
    }

    use super::*;

    fn clip(kind: &str, track: usize, start: f64, duration: f64, source_start: f64) -> ExportClip {
        let kind_of = match kind {
            "audio" => ClipKind::Audio,
            "image" => ClipKind::Image,
            _ => ClipKind::Video,
        };
        ExportClip {
            path: format!("{kind}.mp4"),
            source_start,
            ..ExportClip::blank(kind_of, start, duration, track)
        }
    }

    fn spec(kind: &str, duration: f64) -> Option<TransitionSpec> {
        Some(TransitionSpec {
            kind: kind.to_owned(),
            duration,
            params: BTreeMap::new(),
        })
    }

    /// The monitor draws a wipe and a fade to black as the export does:
    /// halfway through the wipe the old picture on one side and the new on
    /// the other, and black at the fade's cut. It used to show a dissolve
    /// for the wipe and nothing at all for the fade, whose filters counted
    /// decoded frames the monitor's pooled seeks never had.
    #[test]
    fn the_monitor_draws_wipes_and_fades_as_the_export_does() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let (width, height) = (64_u32, 36_u32);
        let solid = |name: &str, colour: [u8; 3]| -> Option<String> {
            let path = std::env::temp_dir()
                .join(format!("concat-preview-{name}-{}.mp4", std::process::id()));
            let mut encoder = Encoder::create(
                &path,
                width,
                height,
                FrameRate::THIRTY,
                &EncodeOptions {
                    crf: 12,
                    ..EncodeOptions::default()
                },
            )
            .ok()?;
            let mut frame = Frame::black(width, height);
            frame.fill([colour[0], colour[1], colour[2], 255]);
            for _ in 0..90 {
                encoder.write_frame(&frame).expect("writes");
            }
            encoder.finish().expect("finishes");
            Some(path.to_string_lossy().into_owned())
        };
        let (Some(red), Some(blue)) = (solid("red", [220, 30, 30]), solid("blue", [30, 30, 220]))
        else {
            return; // no ffmpeg here
        };
        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let look = |kind: &str, time: f64, x: f64| -> [u8; 3] {
            let mut first = clip("video", 0, 0.0, 2.0, 0.0);
            first.path = red.clone();
            let mut second = clip("video", 0, 2.0, 1.0, 1.0);
            second.path = blue.clone();
            second.transition = spec(kind, 1.0);
            for one in [&mut first, &mut second] {
                one.media_width = Some(width);
                one.media_height = Some(height);
            }
            let request = PreviewFrameRequest {
                canvas: [0, 0, 0, 255],
                time,
                width,
                height,
                rate_num: 30,
                rate_den: 1,
                clips: vec![first, second],
                color_space: concat_project::model::ColorSpace::Sdr,
            };
            let bytes = preview_frame(&pool, &request).expect("previews");
            let (px, py) = ((f64::from(width) * x) as u32, height / 2);
            let i = ((py * width + px) * 4) as usize;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        let near = |got: [u8; 3], want: [u8; 3]| {
            got.iter()
                .zip(want)
                .all(|(got, want)| (i16::from(*got) - i16::from(want)).abs() <= 40)
        };
        for (kind, time, x, want) in [
            ("wipe-left", 2.0, 0.2, [220, 30, 30]),
            ("wipe-left", 2.0, 0.8, [30, 30, 220]),
            ("wipe-right", 2.0, 0.2, [30, 30, 220]),
            ("wipe-right", 2.0, 0.8, [220, 30, 30]),
            ("fade-black", 2.0, 0.5, [0, 0, 0]),
        ] {
            let got = look(kind, time, x);
            assert!(
                near(got, want),
                "{kind} at {time}s, {x} across: the monitor shows {got:?}, not {want:?}"
            );
        }
        let _ = std::fs::remove_file(&red);
        let _ = std::fs::remove_file(&blue);
    }

    /// The chain as it was met in an edit: three clips with a transition at
    /// each cut and a logo on the track above. The third clip shared the
    /// logo's lane, so the monitor and the export drew one or the other for
    /// the whole clip, whichever was placed last, and the clip was black
    /// under the logo. Both draw now, whatever order the clips come in.
    /// Skips without FFmpeg or a GPU.
    #[test]
    fn a_logo_over_a_chain_of_transitions_and_the_clips_beneath_it_all_draw() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let (width, height) = (64_u32, 64_u32);
        let solid = |name: &str, colour: [u8; 3]| -> Option<String> {
            let path = std::env::temp_dir()
                .join(format!("concat-chain-{name}-{}.mp4", std::process::id()));
            let mut encoder = Encoder::create(
                &path,
                width,
                height,
                FrameRate::THIRTY,
                &EncodeOptions {
                    crf: 12,
                    ..EncodeOptions::default()
                },
            )
            .ok()?;
            let mut frame = Frame::black(width, height);
            frame.fill([colour[0], colour[1], colour[2], 255]);
            for _ in 0..90 {
                encoder.write_frame(&frame).expect("writes");
            }
            encoder.finish().expect("finishes");
            Some(path.to_string_lossy().into_owned())
        };
        let colours = [
            ("red", [220, 30, 30]),
            ("green", [30, 200, 30]),
            ("blue", [30, 30, 220]),
            ("white", [235, 235, 235]),
        ];
        let paths: Vec<String> = colours
            .iter()
            .filter_map(|(name, colour)| solid(name, *colour))
            .collect();
        let cleanup = || {
            for path in &paths {
                let _ = std::fs::remove_file(path);
            }
        };
        if paths.len() < colours.len() || WgpuCompositor::new().is_none() {
            cleanup();
            return; // no ffmpeg or no renderer here
        }

        let footage = |n: usize, track: usize, start: f64, source_start: f64| {
            let mut one = clip("video", track, start, 2.0, source_start);
            one.path = paths[n].clone();
            one.media_width = Some(width);
            one.media_height = Some(height);
            one.media_duration = Some(3.0);
            one
        };
        let mut chain = vec![
            footage(0, 0, 0.0, 0.5),
            footage(1, 0, 2.0, 0.5),
            footage(2, 0, 4.0, 0.5),
        ];
        chain[1].transition = spec("concat.dissolve", 0.5);
        chain[2].transition = spec("concat.whip-pan", 0.5);
        // A logo a quarter of the frame across, in the bottom right corner,
        // over all three clips.
        let mut logo = footage(3, 1, 0.0, 0.0);
        logo.duration = 6.0;
        logo.scale = 0.25;
        logo.offset_x = 0.375;
        logo.offset_y = 0.375;

        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let pixel = |clips: &[ExportClip], time: f64, x: u32, y: u32| -> [u8; 3] {
            let request = PreviewFrameRequest {
                canvas: [0, 0, 0, 255],
                time,
                width,
                height,
                rate_num: 30,
                rate_den: 1,
                clips: clips.to_vec(),
                color_space: concat_project::model::ColorSpace::Sdr,
            };
            let bytes = preview_frame(&pool, &request).expect("previews");
            let i = ((y * width + x) * 4) as usize;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        let near = |got: [u8; 3], want: [u8; 3]| {
            got.iter()
                .zip(want)
                .all(|(got, want)| (i16::from(*got) - i16::from(want)).abs() <= 40)
        };
        // On one shared lane, the logo placed after the chain hid the third
        // clip and the logo placed before it was hidden by the third clip.
        for logo_first in [false, true] {
            let mut clips = chain.clone();
            if logo_first {
                clips.insert(0, logo.clone());
            } else {
                clips.push(logo.clone());
            }
            for (time, want) in [
                (1.0, [220, 30, 30]),
                (3.0, [30, 200, 30]),
                (5.0, [30, 30, 220]),
            ] {
                let centre = pixel(&clips, time, width / 2, height / 2);
                assert!(
                    near(centre, want),
                    "logo first: {logo_first}; at {time}s the clip shows {centre:?}, not {want:?}"
                );
                let corner = pixel(&clips, time, width - 8, height - 8);
                assert!(
                    near(corner, [235, 235, 235]),
                    "logo first: {logo_first}; at {time}s the logo shows {corner:?}"
                );
            }
        }
        cleanup();
    }

    /// The monitor draws a crop and a flip as the export does: the crop in
    /// the source's own terms, then the mirror, the kept part fitted and
    /// centred with bars around it. The monitor reads an untreated frame
    /// at its decoded level and leaves the fit, crop and flip to the frame
    /// plan, so this is what holds the two paths to one picture.
    #[test]
    fn the_monitor_crops_and_flips_as_the_export_does() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let (width, height) = (128_u32, 72_u32);
        let path = std::env::temp_dir().join(format!(
            "concat-preview-geometry-{}.mp4",
            std::process::id()
        ));
        let Ok(mut encoder) = Encoder::create(
            &path,
            width,
            height,
            FrameRate::THIRTY,
            &EncodeOptions {
                crf: 12,
                ..EncodeOptions::default()
            },
        ) else {
            return; // no ffmpeg here
        };
        // Top left red, top right green, bottom left blue, bottom right
        // yellow.
        let colours = [[220, 30, 30], [30, 200, 30], [30, 30, 220], [230, 220, 30]];
        let mut frame = Frame::black(width, height);
        for y in 0..height {
            for x in 0..width {
                let [r, g, b] =
                    colours[usize::from(y >= height / 2) * 2 + usize::from(x >= width / 2)];
                let at = ((y * width + x) * 4) as usize;
                frame.pixels_mut()[at..at + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
        for _ in 0..30 {
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");

        let mut request_clip = clip("video", 0, 0.0, 1.0, 0.0);
        request_clip.path = path.to_string_lossy().into_owned();
        request_clip.media_width = Some(width);
        request_clip.media_height = Some(height);
        request_clip.crop = Some([0.0, 0.5, 0.0, 0.0]);
        request_clip.flip_h = true;
        let request = PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 0.5,
            width,
            height,
            rate_num: 30,
            rate_den: 1,
            clips: vec![request_clip],
            color_space: concat_project::model::ColorSpace::Sdr,
        };
        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let bytes = preview_frame(&pool, &request).expect("previews");
        let _ = std::fs::remove_file(&path);
        let at = |x: f64, y: f64| {
            let (px, py) = (
                (f64::from(width) * x) as u32,
                (f64::from(height) * y) as u32,
            );
            let i = ((py * width + px) * 4) as usize;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        let near = |got: [u8; 3], want: [u8; 3]| {
            got.iter()
                .zip(want)
                .all(|(got, want)| (i16::from(*got) - i16::from(want)).abs() <= 40)
        };
        // The bottom half kept, mirrored: yellow on the left, blue on the
        // right, black bars above and below.
        for ((x, y), want) in [
            ((0.25, 0.5), colours[3]),
            ((0.75, 0.5), colours[2]),
            ((0.5, 0.05), [0, 0, 0]),
            ((0.5, 0.95), [0, 0, 0]),
        ] {
            let got = at(x, y);
            assert!(
                near(got, want),
                "at ({x}, {y}) the monitor shows {got:?}, not {want:?}"
            );
        }
    }

    /// End to end against a real FFmpeg: the paused monitor's frame must show
    /// the footage, not an empty composite. Skips silently without FFmpeg.
    #[test]
    fn preview_frame_shows_the_footage_not_black() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let path =
            std::env::temp_dir().join(format!("concat-preview-test-{}.mp4", std::process::id()));
        let Ok(mut encoder) =
            Encoder::create(&path, 64, 64, FrameRate::THIRTY, &EncodeOptions::default())
        else {
            return; // no ffmpeg here
        };
        for _ in 0..30 {
            let mut frame = Frame::black(64, 64);
            frame.fill([200, 30, 30, 255]);
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");

        let mut request_clip = clip("video", 0, 0.0, 1.0, 0.0);
        request_clip.path = path.to_string_lossy().into_owned();
        request_clip.media_width = Some(64);
        request_clip.media_height = Some(64);
        let request = PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 0.5,
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            clips: vec![request_clip],
            color_space: concat_project::model::ColorSpace::Sdr,
        };

        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let bytes = preview_frame(&pool, &request).expect("previews");
        assert_eq!(bytes.len(), 64 * 64 * 4);
        let centre = (32 * 64 + 32) * 4;
        assert!(
            bytes[centre] > 120 && bytes[centre + 1] < 90,
            "centre pixel should be red-ish, got {:?}",
            &bytes[centre..centre + 4],
        );

        // A clip trimmed past its media's end: the paused monitor at that
        // time must show the last real frame, not a black composite and not
        // an error.
        let mut outliving = clip("video", 0, 0.0, 3.0, 0.0);
        outliving.path = path.to_string_lossy().into_owned();
        let late = PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 2.5,
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            clips: vec![outliving],
            color_space: concat_project::model::ColorSpace::Sdr,
        };
        let bytes = preview_frame(&pool, &late).expect("previews past the media's end");
        assert!(
            bytes[centre] > 120 && bytes[centre + 1] < 90,
            "past the end should freeze on the last frame, got {:?}",
            &bytes[centre..centre + 4],
        );

        // A clip with an effect: the paused monitor must show the treated
        // pixels, not the raw decode. Red footage through Mono comes back
        // grey.
        let mut effected = clip("video", 0, 0.0, 1.0, 0.0);
        effected.path = path.to_string_lossy().into_owned();
        effected.media_width = Some(64);
        effected.media_height = Some(64);
        effected.effects = vec![AppliedFilter::new("concat.mono")];
        let filtered = PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 0.5,
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            clips: vec![effected],
            color_space: concat_project::model::ColorSpace::Sdr,
        };
        let bytes = preview_frame(&pool, &filtered).expect("previews with an effect");
        assert!(
            bytes[centre] < 200 && bytes[centre].abs_diff(bytes[centre + 1]) < 16,
            "the effect must be drawn into the paused frame, got {:?}",
            &bytes[centre..centre + 4],
        );

        let _ = std::fs::remove_file(&path);
    }

    /// A fresh adjustment layer - the colour panel's package at its
    /// defaults, laid over the footage through the command the library
    /// uses - leaves the picture exactly as it was, on the monitor's plan
    /// and through the export's compositing alike; graded, it changes the
    /// picture and the two still agree (#249). Skips without FFmpeg or a
    /// GPU.
    #[test]
    fn a_fresh_adjustment_layer_changes_nothing_on_the_monitor_or_in_the_export() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};
        use concat_project::commands::{ClipPatch, NewMedia};
        use concat_project::model::MediaKind;
        use concat_project::{Command, Editor};

        let (width, height) = (64_u32, 64_u32);
        let path = std::env::temp_dir().join(format!(
            "concat-adjustment-layer-{}.mp4",
            std::process::id()
        ));
        let Ok(mut encoder) = Encoder::create(
            &path,
            width,
            height,
            FrameRate::THIRTY,
            &EncodeOptions {
                crf: 12,
                ..EncodeOptions::default()
            },
        ) else {
            return; // no ffmpeg here
        };
        // Something in every channel at every level, so a grade that moved
        // any of them would show.
        let mut picture = Frame::black(width, height);
        for y in 0..height {
            for x in 0..width {
                picture.set_pixel(x, y, [(x * 4) as u8, (y * 4) as u8, 150, 255]);
            }
        }
        for _ in 0..60 {
            encoder.write_frame(&picture).expect("writes");
        }
        encoder.finish().expect("finishes");
        let Some(mut gpu) = WgpuCompositor::new() else {
            let _ = std::fs::remove_file(&path);
            return; // no renderer here
        };

        let mut editor = Editor::new();
        let media_id = editor
            .apply(Command::AddMedia {
                item: NewMedia {
                    path: path.to_string_lossy().into_owned(),
                    name: "gradient.mp4".into(),
                    duration: Some(2.0),
                    kind: MediaKind::Video,
                    width: Some(width),
                    height: Some(height),
                    frame_rate: None,
                    frame_rate_fraction: None,
                    video_codec: None,
                    audio_codec: None,
                    has_audio: false,
                    audio_tracks: Vec::new(),
                    origin: None,
                    color_space: Default::default(),
                },
            })
            .expect("adds media")
            .created_id
            .expect("an id");
        let track_id = editor.project().timelines[0].tracks[0].id.clone();
        editor
            .apply(Command::AddClip {
                media_id,
                track_id,
                start: 0.0,
                ripple: false,
            })
            .expect("adds the footage");
        let plain = flatten::flatten_timeline(editor.project(), None);
        let layer_id = editor
            .apply(Command::AddLayerClip {
                track_id: None,
                start: 0.0,
                duration: Some(2.0),
                effect_id: "concat.adjust".into(),
                name: "Adjustment".into(),
                sound: false,
            })
            .expect("adds the layer")
            .created_id
            .expect("an id");
        let fresh = flatten::flatten_timeline(editor.project(), None);
        assert!(
            fresh
                .iter()
                .any(|clip| clip.kind == ClipKind::Layer && clip.track > 0),
            "the layer is over the footage"
        );

        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let request = |clips: Vec<ExportClip>| PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 1.0,
            width,
            height,
            rate_num: 30,
            rate_den: 1,
            clips,
            color_space: concat_project::model::ColorSpace::Sdr,
        };
        // The window draws the plan with every live treatment folded in;
        // the export draws through `composite_treated`.
        let mut both = |clips: Vec<ExportClip>| -> (Frame, Frame) {
            let sources = preview_sources(&pool, &request(clips)).expect("previews");
            let monitor = gpu.render(sources.plan());
            let export = sources.composite(&mut gpu);
            (monitor, export)
        };
        let furthest = |a: &Frame, b: &Frame| -> u8 {
            a.pixels()
                .iter()
                .zip(b.pixels())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0)
        };

        let (before, before_export) = both(plain);
        assert_eq!(furthest(&before, &before_export), 0, "untreated");
        let (monitor, export) = both(fresh);
        assert!(
            furthest(&before, &monitor) <= 1,
            "a fresh adjustment layer moved the monitor's picture by {}",
            furthest(&before, &monitor)
        );
        assert!(
            furthest(&before, &export) <= 1,
            "a fresh adjustment layer moved the exported picture by {}",
            furthest(&before, &export)
        );

        // A stop up: the picture changes, the same on both.
        let mut graded = AppliedFilter::new("concat.adjust");
        graded.params.insert("exposure".into(), 1.0);
        editor
            .apply(Command::UpdateClip {
                clip_id: layer_id,
                patch: ClipPatch {
                    video_effects: Some(vec![graded]),
                    ..ClipPatch::default()
                },
            })
            .expect("grades the layer");
        let (monitor, export) = both(flatten::flatten_timeline(editor.project(), None));
        eprintln!(
            "a stop up moves the picture by {} at most; monitor and export differ by {}",
            furthest(&before, &monitor),
            furthest(&monitor, &export)
        );
        assert!(
            furthest(&before, &monitor) > 20,
            "a stop up must show on the monitor"
        );
        assert!(
            furthest(&monitor, &export) <= 1,
            "the monitor and the export disagree by {}",
            furthest(&monitor, &export)
        );
        let _ = std::fs::remove_file(&path);
    }

    /// A still keeps its own shape on the monitor: a portrait photograph
    /// in a square frame stands in the middle with the stage either side
    /// of it, not stretched across the frame (#229). Skips without FFmpeg.
    #[test]
    fn a_still_keeps_its_shape_on_the_monitor() {
        use concat_core::frame::Frame;

        let path = std::env::temp_dir()
            .join(format!("concat-preview-still-test-{}.jpg", std::process::id()));
        let mut tall = Frame::black(32, 64);
        tall.fill([200, 30, 30, 255]);
        let Ok(bytes) = concat_media::jpeg(&tall, 90) else {
            return; // no ffmpeg here
        };
        std::fs::write(&path, bytes).expect("writes the still");

        let mut still = clip("image", 0, 0.0, 1.0, 0.0);
        still.path = path.to_string_lossy().into_owned();
        still.media_width = Some(32);
        still.media_height = Some(64);
        let request = PreviewFrameRequest {
            canvas: [0, 0, 0, 255],
            time: 0.5,
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            clips: vec![still],
            color_space: concat_project::model::ColorSpace::Sdr,
        };

        let pool = concat_media::ReaderPool::new(16 * 1024 * 1024, 2);
        let bytes = preview_frame(&pool, &request).expect("previews a still");
        assert_eq!(bytes.len(), 64 * 64 * 4);
        let at = |x: usize, y: usize| {
            let index = (y * 64 + x) * 4;
            [bytes[index], bytes[index + 1], bytes[index + 2]]
        };
        let centre = at(32, 32);
        assert!(
            centre[0] > 120 && centre[1] < 90,
            "the still is drawn in the middle, got {centre:?}"
        );
        for x in [2, 61] {
            let edge = at(x, 32);
            assert!(
                edge[0] < 90,
                "the stage shows either side of a portrait still, got {edge:?} at x={x}"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    /// The folder the file goes in is made by the export: a phone's
    /// Movies folder does not exist until the first export (#280).
    #[test]
    fn an_export_makes_the_folder_it_writes_into() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let root = std::env::temp_dir().join(format!(
            "concat-export-folder-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos())
        ));
        let source = std::env::temp_dir()
            .join(format!("concat-export-folder-source-{}.mp4", std::process::id()));
        let Ok(mut encoder) = Encoder::create(
            &source,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions::default(),
        ) else {
            return; // no ffmpeg here
        };
        for _ in 0..6 {
            encoder.write_frame(&Frame::black(64, 64)).expect("writes");
        }
        encoder.finish().expect("finishes");

        let mut footage = clip("video", 0, 0.0, 0.2, 0.0);
        footage.path = source.to_string_lossy().into_owned();
        footage.media_width = Some(64);
        footage.media_height = Some(64);
        let nested = root.join("Movies").join("Concat");
        let request = ExportRequest {
            canvas: [0, 0, 0, 255],
            output: nested.join("out.mp4").to_string_lossy().into_owned(),
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            crf: 30,
            preset: "ultrafast".into(),
            codec: VideoCodec::H264,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips: vec![footage],
        };
        assert!(!nested.exists());
        let cancel = AtomicBool::new(false);
        let mut progress = |_: i64, _: i64, _: &'static str| {};
        let reporter = Reporter {
            progress: &mut progress,
            cancel: &cancel,
        };
        // Whether or not this machine can draw the frames, the folder is
        // there before the first one is asked for.
        let result = render_on(&request, None, reporter);
        assert!(nested.is_dir(), "the export makes its folder: {result:?}");
        if result.is_ok() {
            assert!(nested.join("out.mp4").is_file());
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&source);
    }

    /// Exercise the complete GPU resolve -> NV12 readback -> encoder-worker
    /// path, including the export's format selection. CI opts into the
    /// software adapter so this runs on hosted Mesa as well as real GPUs.
    #[test]
    fn export_path_sends_nv12_frames_to_the_encoder() {
        if std::env::var_os("CONCAT_TEST_NV12").is_none() {
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "aurora-export-nv12-e2e-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&root);
        let source = root.join("source.mp4");
        let output = root.join("out.mp4");
        let source_options = EncodeOptions {
            hardware: false,
            software_only: true,
            preset: "ultrafast".to_owned(),
            ..EncodeOptions::default()
        };
        let mut source_encoder = match Encoder::create(
            &source,
            64,
            64,
            FrameRate::THIRTY,
            &source_options,
        ) {
            Ok(encoder) => encoder,
            Err(error) if std::env::var_os("CONCAT_REQUIRE_NV12").is_some() => {
                panic!("CI requires a software H.264 encoder for the NV12 export test: {error}");
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&root);
                return; // no software H.264 encoder in this FFmpeg build
            }
        };
        for frame in 0..6 {
            let mut picture = Frame::black(64, 64);
            picture.fill([frame as u8 * 24, 80, 180, 255]);
            source_encoder.write_frame(&picture).expect("source frame writes");
        }
        source_encoder.finish().expect("source finishes");

        let mut footage = clip("video", 0, 0.0, 0.2, 0.0);
        footage.path = source.to_string_lossy().into_owned();
        footage.media_width = Some(64);
        footage.media_height = Some(64);
        footage.has_audio = Some(false);
        let request = ExportRequest {
            canvas: [0, 0, 0, 255],
            output: output.to_string_lossy().into_owned(),
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            crf: 30,
            preset: "ultrafast".into(),
            codec: VideoCodec::H264,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips: vec![footage],
        };
        NV12_EXPORT_JOBS_FOR_TEST.store(0, Ordering::Relaxed);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: i64, _: i64, _: &'static str| {};
        let reporter = Reporter {
            progress: &mut progress,
            cancel: &cancel,
        };
        render_on(&request, None, reporter).expect("the NV12 export finishes");
        assert!(
            NV12_EXPORT_JOBS_FOR_TEST.load(Ordering::Relaxed) > 0,
            "the export must send at least one NV12 frame to the encoder worker"
        );
        let info = concat_media::probe(&output).expect("the exported file probes");
        assert_eq!(info.video.expect("a video stream").width, 64);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A compositor that fails a frame - one the device refused, or did not
    /// finish within `DEVICE_WAIT` - does not hang the export or end it:
    /// the frame is drawn again on a fresh device and the file is written
    /// (#297). Lent dead, so its first frame is a failed one.
    #[test]
    fn an_export_goes_on_past_a_failed_frame() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        let Some(mut failing) = WgpuCompositor::new() else {
            return; // nothing to draw on here
        };
        // Wider than any GPU makes a texture.
        let mut wide = Frame::transparent(1 << 17, 2);
        wide.fill([255, 255, 255, 255]);
        failing.render(&FramePlan {
            layers: vec![PlannedLayer::picture(
                concat_render::detached_clip(),
                Arc::new(wide),
            )],
            ..FramePlan::empty(16, 16)
        });
        assert!(failing.lost(), "the refused frame failed");

        let dir = std::env::temp_dir().join(format!("concat-export-failed-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let source = dir.join("source.mp4");
        let Ok(mut encoder) = Encoder::create(
            &source,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions::default(),
        ) else {
            return; // no ffmpeg here
        };
        for _ in 0..6 {
            encoder.write_frame(&Frame::black(64, 64)).expect("writes");
        }
        encoder.finish().expect("finishes");
        let mut footage = clip("video", 0, 0.0, 0.2, 0.0);
        footage.path = source.to_string_lossy().into_owned();
        footage.media_width = Some(64);
        footage.media_height = Some(64);
        let output = dir.join("out.mp4");
        let request = ExportRequest {
            canvas: [0, 0, 0, 255],
            output: output.to_string_lossy().into_owned(),
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            crf: 30,
            preset: "ultrafast".into(),
            codec: VideoCodec::H264,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips: vec![footage],
        };
        let cancel = AtomicBool::new(false);
        let mut progress = |_: i64, _: i64, _: &'static str| {};
        let reporter = Reporter {
            progress: &mut progress,
            cancel: &cancel,
        };
        let result = render_on(&request, Some(failing), reporter);
        let _ = std::fs::remove_dir_all(&dir);
        result.expect("the export goes on on a fresh device");
    }

    /// An export in an alpha codec writes its own container with its sound
    /// in it - a .mov of ProRes and AAC, a .webm of VP9 and Opus - and one
    /// named for another container is refused before a frame is drawn.
    #[test]
    fn an_alpha_export_writes_its_own_container_with_its_sound() {
        use concat_core::frame::Frame;
        use concat_media::{EncodeOptions, Encoder, FrameSink};

        if WgpuCompositor::new().is_none() {
            eprintln!("nothing to draw on here; skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("concat-export-alpha-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let source = dir.join("source.mp4");
        let Ok(mut encoder) = Encoder::create(
            &source,
            64,
            64,
            FrameRate::THIRTY,
            &EncodeOptions::default(),
        ) else {
            return; // no ffmpeg here
        };
        let mut red = Frame::black(64, 64);
        red.fill([200, 40, 40, 255]);
        for _ in 0..15 {
            encoder.write_frame(&red).expect("writes");
        }
        encoder.finish().expect("finishes");
        // Half a second of a 440 Hz tone, 16-bit stereo at 48 kHz.
        let tone = dir.join("tone.wav");
        {
            let samples: Vec<u8> = (0..24_000)
                .flat_map(|index| {
                    let t = f64::from(index) / 48_000.0;
                    let value = (0.5 * (std::f64::consts::TAU * 440.0 * t).sin() * 32767.0) as i16;
                    let [low, high] = value.to_le_bytes();
                    [low, high, low, high]
                })
                .collect();
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            for (value, width) in [
                (16u32, 4),
                (1, 2),
                (2, 2),
                (48_000, 4),
                (192_000, 4),
                (4, 2),
                (16, 2),
            ] {
                bytes.extend_from_slice(&value.to_le_bytes()[..width]);
            }
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&(samples.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&samples);
            std::fs::write(&tone, bytes).expect("writes the tone");
        }

        let mut footage = clip("video", 0, 0.0, 0.5, 0.0);
        footage.path = source.to_string_lossy().into_owned();
        footage.media_width = Some(64);
        footage.media_height = Some(64);
        footage.has_audio = Some(false);
        // Half the frame's size on a clear canvas: the corners are what
        // the file has to keep clear, and the middle the picture (#456).
        footage.scale = 0.5;
        let mut sound = clip("audio", 1, 0.0, 0.5, 0.0);
        sound.path = tone.to_string_lossy().into_owned();
        sound.has_audio = Some(true);
        let request = |codec: VideoCodec, output: &Path| ExportRequest {
            canvas: [0, 0, 0, 0],
            output: output.to_string_lossy().into_owned(),
            width: 64,
            height: 64,
            rate_num: 30,
            rate_den: 1,
            crf: 30,
            preset: "ultrafast".into(),
            codec,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 0,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips: vec![footage.clone(), sound.clone()],
        };
        let render = |request: &ExportRequest| {
            let cancel = AtomicBool::new(false);
            let mut progress = |_: i64, _: i64, _: &'static str| {};
            let reporter = Reporter {
                progress: &mut progress,
                cancel: &cancel,
            };
            render_on(request, None, reporter)
        };

        for (codec, picture, heard) in [
            (VideoCodec::ProRes4444, "prores", "aac"),
            (VideoCodec::Vp9Alpha, "vp9", "opus"),
        ] {
            if !codec.available() {
                eprintln!("{} not in the linked FFmpeg; skipped", codec.label());
                continue;
            }
            let misnamed = dir.join("overlay.mp4");
            let error = render(&request(codec, &misnamed)).expect_err("an .mp4 is refused");
            assert!(error.contains(codec.container()), "{error}");
            assert!(!misnamed.exists());

            let output = dir.join(format!("overlay.{}", codec.container()));
            let written = render(&request(codec, &output))
                .unwrap_or_else(|error| panic!("{}: {error}", codec.label()));
            assert_eq!(Path::new(&written), output);
            let info = concat_media::probe(&output).expect("probes");
            assert_eq!(info.video.expect("a picture").codec, picture);
            assert_eq!(info.audio.expect("a sound").codec, heard);
            let mut decoder = Decoder::open(&output, &DecodeOptions::default()).expect("opens");
            let frame = decoder.next_frame().expect("decodes").expect("a frame");
            let corner = frame.pixel(2, 2).expect("a pixel");
            let middle = frame.pixel(32, 32).expect("a pixel");
            assert!(corner[3] <= 4, "{}: the corner is {corner:?}", codec.label());
            assert!(middle[3] >= 250, "{}: the middle is {middle:?}", codec.label());
            assert!(
                middle[0].abs_diff(200) <= 12 && middle[1].abs_diff(40) <= 12,
                "{}: the middle is {middle:?}",
                codec.label()
            );
            let leftovers: Vec<_> = std::fs::read_dir(&dir)
                .expect("lists")
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_name().to_string_lossy().contains(".concat-"))
                .collect();
            assert!(leftovers.is_empty(), "scratch files are removed");
        }

        // An .mp4 keeps no alpha, so the clear canvas is laid over black as
        // the frame is drawn: a half-faded picture comes out half way to
        // black, not at its full colour with the alpha dropped after.
        let mut faded = footage.clone();
        faded.opacity = 0.5;
        let output = dir.join("flat.mp4");
        render(&ExportRequest {
            clips: vec![faded],
            ..request(VideoCodec::H264, &output)
        })
        .expect("an .mp4 of a clear canvas renders");
        let mut decoder = Decoder::open(&output, &DecodeOptions::default()).expect("opens");
        let frame = decoder.next_frame().expect("decodes").expect("a frame");
        let middle = frame.pixel(32, 32).expect("a pixel");
        assert!((130..=170).contains(&middle[0]), "the middle is {middle:?}");
        let corner = frame.pixel(2, 2).expect("a pixel");
        assert!(corner[0] <= 8 && corner[3] == 255, "the corner is {corner:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A device that dies under an export is replaced: first by a fresh
    /// one on the GPU, then by the software adapter; the third death ends
    /// the export with a message that says how many there were.
    #[test]
    fn an_export_gives_up_after_enough_device_losses() {
        let Err(error) = recovered(DEVICE_LOSSES, false) else {
            panic!("a third loss gives up");
        };
        assert!(error.contains("lost 3 times"), "{error}");
        assert!(error.contains("not answering"), "{error}");
        if WgpuCompositor::new().is_some() {
            let fresh = recovered(1, true).expect("a machine that draws opens another device");
            assert!(!fresh.lost());
        }
    }

    /// A slow export still moves: a frame that took over a second is
    /// reported whatever its number, and a fast one every fifteen frames
    /// as before.
    #[test]
    fn a_slow_export_reports_every_second() {
        let quick = std::time::Duration::from_millis(30);
        assert!(progress_due(0, quick));
        assert!(!progress_due(1, quick));
        assert!(progress_due(15, quick));
        assert!(progress_due(1, std::time::Duration::from_millis(1200)));
        assert!(progress_due(7, PROGRESS_INTERVAL));
    }

    /// A phone's chip that stops taking frames part way through an export
    /// sends the export round once more on the CPU's encoder; a second
    /// stall, or any other failure, ends it with words that say what was
    /// tried (#491).
    #[test]
    fn a_stalled_hardware_encoder_is_given_one_more_go_in_software() {
        let failure = |stalled_on_hardware: bool,
                       stalled_on_software: bool,
                       opened_component: Option<String>| EncoderFailure {
            frame: 120,
            message: "encode failed for out.mp4: the encoder took no frame for 10 seconds"
                .to_owned(),
            stalled_on_hardware,
            stalled_on_software,
            opened_component,
        };

        let mut options = EncodeOptions::default();
        again_in_software(&failure(true, false, None), &mut options, 480)
            .expect("the first stall on hardware goes again");
        assert!(options.software_only, "and goes again on the CPU");
        assert!(options.avoid_component.is_none());

        // Once: a stall on the CPU, or anything else, then fails.
        let error = again_in_software(&failure(false, true, None), &mut options, 480)
            .expect_err("the CPU stalling too ends the export");
        assert!(error.contains("software encoder"), "{error}");
        assert!(error.contains("took no frame for 10 seconds"), "{error}");
        assert!(options.software_only);
        let error = again_in_software(&failure(true, false, None), &mut options, 480)
            .expect_err("never a third pass, whatever the encoder says");
        assert!(error.contains("software encoder failed"), "{error}");

        // A stall on the CPU first, or a failure that is not a stall, is
        // said as it always was.
        let mut cpu_first = EncodeOptions::default();
        assert_eq!(
            again_in_software(&failure(false, true, None), &mut cpu_first, 480),
            Err("encode failed for out.mp4: the encoder took no frame for 10 seconds".to_owned())
        );
        let refused = EncoderFailure {
            frame: 30,
            message: "write packet failed for out.mp4: No space left on device".to_owned(),
            stalled_on_hardware: false,
            stalled_on_software: false,
            opened_component: None,
        };
        let mut options = EncodeOptions::default();
        assert!(again_in_software(&refused, &mut options, 480).is_err());
        assert!(!cpu_first.software_only && !options.software_only);
    }

    /// A phone whose chip would not open at all encodes on Android's own
    /// software component; should that go quiet part way through, the
    /// export goes once more past it, on another component, rather than
    /// ending on an encoder it never wanted (#491).
    #[test]
    fn a_stalled_software_component_is_passed_over_for_its_fellow() {
        let component_stall = EncoderFailure {
            frame: 120,
            message: "encode failed for out.mp4: the encoder took no frame for 10 seconds"
                .to_owned(),
            stalled_on_hardware: false,
            stalled_on_software: true,
            opened_component: Some("c2.android.avc.encoder".to_owned()),
        };
        let mut options = EncodeOptions::default();
        again_in_software(&component_stall, &mut options, 480)
            .expect("the component's stall goes again");
        assert!(options.software_only, "and on the CPU alone");
        assert_eq!(
            options.avoid_component.as_deref(),
            Some("c2.android.avc.encoder"),
            "the quiet component is never asked again"
        );

        // And once only: the second component stalling ends the export.
        let second = EncoderFailure {
            opened_component: Some("OMX.google.h264.encoder".to_owned()),
            ..component_stall
        };
        let error = again_in_software(&second, &mut options, 480)
            .expect_err("never a third pass");
        assert!(error.contains("software encoder failed"), "{error}");
    }

    /// Only Linux is told to install a software renderer: a phone has
    /// nothing to install, and Windows and macOS have theirs built in.
    #[test]
    fn the_no_renderer_advice_fits_the_platform() {
        assert_eq!(
            NO_RENDERER.contains("lavapipe"),
            cfg!(target_os = "linux"),
            "{NO_RENDERER}"
        );
        if cfg!(any(target_os = "android", target_os = "ios")) {
            assert!(NO_RENDERER.contains("GPU could not be used"));
        }
    }

    /// Two clips cut at 4 s on one track, the incoming one with two
    /// seconds of footage before its in-point and the outgoing one with
    /// six past its out-point, unless a test takes them away.
    fn cut_with_handles() -> Vec<ExportClip> {
        let mut clips = vec![
            clip("video", 0, 0.0, 4.0, 0.0),
            clip("video", 0, 4.0, 4.0, 2.0),
        ];
        clips[0].media_duration = Some(10.0);
        clips
    }

    #[test]
    fn a_cross_fade_is_centred_on_the_cut() {
        let mut clips = cut_with_handles();
        clips[1].transition = spec("cross-fade", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        let b = &clips[1];
        assert_eq!(b.start, 3.5, "starts half the transition before the cut");
        assert_eq!(b.duration, 4.5);
        assert_eq!(
            b.source_start, 1.5,
            "consumes the handle before the in-point"
        );
        assert_eq!(b.video_fade_in, 1.0);
        assert_eq!(b.fade_in, 1.0, "sound rides the picture");
        assert_eq!(b.track, 1, "incoming sits directly above the outgoing clip");

        let a = &clips[0];
        assert_eq!(
            (a.start, a.duration, a.source_start),
            (0.0, 4.5, 0.0),
            "runs on half the transition past the cut"
        );
        assert_eq!(a.fade_out, 1.0, "and its sound fades out across it");
        assert_eq!(a.track, 0, "outgoing stays on its doubled lane");
        assert_eq!(clips.len(), 2, "no hold: both sides have footage");
    }

    /// A clip lengthened for a transition keeps its keys at the instants
    /// they were at, although a key's place is a fraction of the clip.
    #[test]
    fn an_extended_clip_keeps_its_keys_where_they_were() {
        let mut clips = cut_with_handles();
        for (n, at) in [1.0, 0.0].into_iter().enumerate() {
            clips[n].animation.push(ExportKey {
                property: "scale".to_owned(),
                at,
                value: 2.0,
                ease: linear_ease(),
            });
        }
        clips[1].transition = spec("cross-fade", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(keys_on(&clips[0], "scale"), vec![(4.0 / 4.5, 2.0)]);
        assert_eq!(keys_on(&clips[1], "scale"), vec![(0.5 / 4.5, 2.0)]);
    }

    /// A packaged transition's knobs, as set on the cut, reach the span
    /// the compositor combines with: before, every span was built empty and
    /// every transition drew at its defaults, whatever the cut held.
    #[test]
    fn a_packaged_transitions_knobs_reach_its_span() {
        let mut clips = cut_with_handles();
        let mut transition = spec("concat.push", 1.0).expect("a spec");
        transition.params.insert("direction".to_owned(), 2.0);
        clips[1].transition = Some(transition);
        let spans = resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].params.get("direction"), Some(&2.0));
    }

    #[test]
    fn a_packaged_transition_id_overlaps_the_clip_and_emits_a_span() {
        // A transition named by its package id (not one of the seven legacy
        // strings) takes the new path: the same overlap a dissolve gets, plus
        // a `TransitionSpan` for the compositor to combine over.
        let mut clips = cut_with_handles();
        clips[1].transition = spec("concat.dissolve", 1.0);
        let spans = resolve_transitions(&mut clips, FrameRate::THIRTY);

        let b = &clips[1];
        assert_eq!(b.start, 3.5, "centred on the cut, like a dissolve");
        assert_eq!(b.duration, 4.5);
        assert_eq!(b.video_fade_in, 1.0, "the GPU-less fallback dissolve");
        assert_eq!(b.track, 1);
        assert_eq!(clips[0].duration, 4.5);

        assert_eq!(spans.len(), 1, "one packaged transition over the cut");
        let span = &spans[0];
        assert_eq!(span.id, "concat.dissolve");
        assert_eq!(span.to_track, 1, "the incoming clip's own lane");
        assert_eq!(span.start, Rational::new(7, 2));
        assert_eq!(span.end, Rational::new(9, 2));
        assert!((span.progress(Rational::new(7, 2)) - 0.0).abs() < 1e-9);
        assert!((span.progress(Rational::from_int(4)) - 0.5).abs() < 1e-9);
        assert!((span.progress(Rational::new(9, 2)) - 1.0).abs() < 1e-9);
    }

    /// An incoming clip with less footage before its in-point than half
    /// the transition takes what it has - winding the start back further
    /// without the clock played everything after the cut early and ran the
    /// end off the file into black (#236) - and the rest of the overlap
    /// goes after the cut, where the outgoing clip runs on.
    #[test]
    fn a_short_handle_leans_the_overlap_after_the_cut() {
        let mut clips = cut_with_handles();
        clips[1].source_start = 0.25;
        clips[1].fade_in = 0.25;
        clips[1].transition = spec("cross-fade", 2.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        let b = &clips[1];
        assert_eq!((b.start, b.duration, b.source_start), (3.75, 4.25, 0.0));
        assert_eq!(b.video_fade_in, 2.0);
        assert_eq!(b.track, 1);
        assert_eq!(b.fade_in, 2.0, "the dissolve's sound fade");
        assert_eq!(clips[0].duration, 5.75, "runs on for the other 1.75 s");
        assert_eq!(clips.len(), 2, "nothing is held");
    }

    #[test]
    fn an_untrimmed_incoming_clip_starts_the_overlap_at_the_cut() {
        let mut clips = cut_with_handles();
        clips[1].source_start = 0.0;
        clips[1].transition = spec("cross-fade", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        let b = &clips[1];
        assert_eq!((b.start, b.duration, b.source_start), (4.0, 4.0, 0.0));
        assert_eq!(b.track, 1, "above the outgoing clip running on");
        assert_eq!(b.video_fade_in, 1.0);
        assert_eq!(clips[0].duration, 5.0);
    }

    /// An outgoing clip with no footage past its out-point - the file ends
    /// there, or its length is not known - ends at the cut, and its last
    /// frame is held beneath the incoming one for the rest of the overlap.
    #[test]
    fn an_outgoing_clip_without_footage_past_its_end_is_held() {
        let mut clips = cut_with_handles();
        clips[0].media_duration = Some(4.0);
        clips[1].transition = spec("concat.dissolve", 1.0);
        let spans = resolve_transitions(&mut clips, FrameRate::THIRTY);

        let a = &clips[0];
        assert_eq!((a.start, a.duration), (0.0, 4.0), "ends at the cut");
        assert_eq!(clips.len(), 3, "the hold is a clip of its own");
        let hold = &clips[2];
        assert!(hold.hold);
        assert_eq!((hold.start, hold.duration), (4.0, 0.5));
        assert_eq!(
            hold.source_start,
            4.0 - 1.0 / 30.0,
            "the frame the clip ends on"
        );
        assert_eq!(hold.track, 0, "on the outgoing clip's lane");
        assert!(hold.muted);
        assert_eq!(hold.has_audio, Some(false));

        let b = &clips[1];
        assert_eq!((b.start, b.track), (3.5, 1));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].start, Rational::new(7, 2));
        assert_eq!(spans[0].end, Rational::new(9, 2));
        assert_eq!(spans[0].to_track, 1);
    }

    /// A push cannot slide a held frame - the hold carries no keys - so
    /// over an outgoing clip without footage past its end it dissolves;
    /// a keyed placement on the clip is held where its ride leaves it.
    #[test]
    fn a_push_over_a_held_outgoing_frame_becomes_a_dissolve() {
        let mut clips = cut_with_handles();
        clips[0].media_duration = None;
        for (at, value) in [(0.0, 1.0), (1.0, 2.0)] {
            clips[0].animation.push(ExportKey {
                property: "scale".to_owned(),
                at,
                value,
                ease: linear_ease(),
            });
        }
        clips[1].transition = spec("push", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        let hold = &clips[2];
        assert!(hold.animation.is_empty(), "the ride stays on the clip");
        assert_eq!(hold.scale, 2.0, "held where the ride ends");
        assert_eq!(clips[1].video_fade_in, 1.0, "falls back to the dissolve");
        assert!(keys_on(&clips[1], "offsetX").is_empty());
        assert!(keys_on(&clips[0], "offsetX").is_empty());
        assert_eq!(
            keys_on(&clips[0], "scale").len(),
            2,
            "the user's keys are untouched"
        );
    }

    #[test]
    fn a_still_needs_no_handle_to_dissolve() {
        let mut clips = vec![
            clip("video", 0, 0.0, 4.0, 0.0),
            clip("image", 0, 4.0, 4.0, 0.0),
        ];
        clips[1].transition = spec("cross-fade", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[1].video_fade_in, 1.0);
        assert_eq!(
            clips[1].source_start, 0.0,
            "a still has no source clock to rewind"
        );
    }

    /// The keys a resolved transition put on a clip's property, as
    /// `(at, value)` pairs.
    fn keys_on(clip: &ExportClip, property: &str) -> Vec<(f64, f64)> {
        clip.animation
            .iter()
            .filter(|key| key.property == property)
            .map(|key| (key.at, key.value))
            .collect()
    }

    #[test]
    fn a_push_slides_both_pictures_across_the_overlap() {
        let mut clips = cut_with_handles();
        clips[1].transition = spec("push", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        // The overlap is the dissolve's: half a second either side of the
        // cut, the incoming clip on the lane above, sound fading in with
        // it - but no picture fade.
        let b = &clips[1];
        assert_eq!((b.start, b.duration, b.source_start), (3.5, 4.5, 1.5));
        assert_eq!(b.track, 1);
        assert_eq!(b.fade_in, 1.0);
        assert_eq!(b.video_fade_in, 0.0, "a push does not dissolve");
        // The incoming picture comes in from a frame's width to the right
        // over its first second.
        assert_eq!(keys_on(b, "offsetX"), vec![(0.0, 1.0), (1.0 / 4.5, 0.0)]);
        // The outgoing one leaves to the left over its last second.
        assert_eq!(
            keys_on(&clips[0], "offsetX"),
            vec![(1.0 - 1.0 / 4.5, 0.0), (1.0, -1.0)]
        );
        // Both ride the same ease, which is what keeps them edge to edge.
        assert_eq!(clips[0].animation[1].ease, clips[1].animation[1].ease);
        assert_eq!(clips[1].animation[1].ease, EASE_IN_OUT);
    }

    #[test]
    fn a_push_over_a_clip_the_user_keyed_becomes_a_dissolve() {
        let mut clips = cut_with_handles();
        clips[0].animation.push(ExportKey {
            property: "offsetX".to_owned(),
            at: 0.5,
            value: 0.1,
            ease: linear_ease(),
        });
        clips[1].transition = spec("push", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[1].video_fade_in, 1.0, "falls back to the dissolve");
        assert!(
            keys_on(&clips[1], "offsetX").is_empty(),
            "nothing half-applied"
        );
        assert_eq!(
            keys_on(&clips[0], "offsetX").len(),
            1,
            "the user's key is untouched"
        );
    }

    #[test]
    fn a_zoom_scales_both_under_a_dissolve() {
        let mut clips = cut_with_handles();
        clips[1].transition = spec("zoom", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[1].video_fade_in, 1.0);
        assert_eq!(
            keys_on(&clips[1], "scale"),
            vec![(0.0, 1.25), (1.0 / 4.5, 1.0)]
        );
        assert_eq!(
            keys_on(&clips[0], "scale"),
            vec![(1.0 - 1.0 / 4.5, 1.0), (1.0, 1.4)]
        );
    }

    #[test]
    fn a_wipe_is_an_edge_the_plan_draws_until_the_overlap_ends() {
        let mut clips = vec![
            clip("video", 0, 0.0, 4.0, 0.0),
            clip("video", 0, 4.0, 4.0, 2.0),
        ];
        clips[1].transition = spec("wipe-right", 0.5);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        let b = &clips[1];
        assert_eq!((b.start, b.duration), (3.75, 4.25));
        assert_eq!(b.video_fade_in, 0.0, "the edge does the revealing");
        assert_eq!(
            b.transition_shapes,
            vec![TransitionShape::Wipe {
                from_right: false,
                frames: 15
            }]
        );
        assert!(
            clips[0].transition_shapes.is_empty(),
            "the outgoing picture is untouched"
        );
        // The edge stands at (n + 1) / 15 of the width, as the mask filter
        // it replaced did, and is gone once the overlap is over.
        let at = |frame| transitions_at(&clips[1].transition_shapes, frame);
        assert_eq!(
            at(0),
            vec![Transition::Wipe {
                uncovered: 1.0 / 15.0,
                from_right: false
            }]
        );
        assert_eq!(
            at(14),
            vec![Transition::Wipe {
                uncovered: 1.0,
                from_right: false
            }]
        );
        assert!(at(15).is_empty());

        // The other direction uncovers from the right edge.
        let mut clips = vec![
            clip("video", 0, 0.0, 4.0, 0.0),
            clip("video", 0, 4.0, 4.0, 2.0),
        ];
        clips[1].transition = spec("wipe-left", 0.5);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(
            clips[1].transition_shapes,
            vec![TransitionShape::Wipe {
                from_right: true,
                frames: 15
            }]
        );
    }

    #[test]
    fn a_fade_to_black_splits_across_the_cut() {
        let mut clips = vec![
            clip("video", 0, 0.0, 4.0, 0.0),
            clip("video", 0, 4.0, 4.0, 0.0),
        ];
        clips[1].transition = spec("fade-black", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        // Half a second each side at 30fps is 15 frames.
        let black = [0.0; 3];
        assert_eq!(
            clips[0].transition_shapes,
            vec![TransitionShape::FadeOut {
                colour: black,
                start: 105,
                frames: 15
            }]
        );
        assert_eq!(
            clips[1].transition_shapes,
            vec![TransitionShape::FadeIn {
                colour: black,
                frames: 15
            }]
        );
        assert_eq!(clips[1].start, 4.0, "nothing moves for an edge fade");

        // Weighed as FFmpeg's fade did: the picture whole at the fade's
        // first frame out, the colour whole at the first frame in.
        let fade = |shapes: &[TransitionShape], frame| match transitions_at(shapes, frame)[..] {
            [Transition::FadeTo { amount, .. }] => Some(amount),
            _ => None,
        };
        assert_eq!(fade(&clips[0].transition_shapes, 104), None);
        assert_eq!(fade(&clips[0].transition_shapes, 105), Some(0.0));
        assert_eq!(fade(&clips[0].transition_shapes, 119), Some(14.0 / 15.0));
        assert_eq!(fade(&clips[1].transition_shapes, 0), Some(1.0));
        let last = fade(&clips[1].transition_shapes, 14).expect("still fading");
        assert!((last - 1.0 / 15.0).abs() < 1e-6, "was {last}");
        assert_eq!(fade(&clips[1].transition_shapes, 15), None);
    }

    #[test]
    fn a_fade_to_white_names_its_colour() {
        let mut clips = vec![
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("video", 0, 2.0, 2.0, 0.0),
        ];
        clips[1].transition = spec("fade-white", 0.5);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert!(matches!(
            clips[0].transition_shapes[..],
            [TransitionShape::FadeOut {
                colour: [1.0, 1.0, 1.0],
                ..
            }]
        ));
        assert!(matches!(
            clips[1].transition_shapes[..],
            [TransitionShape::FadeIn {
                colour: [1.0, 1.0, 1.0],
                ..
            }]
        ));
    }

    #[test]
    fn transition_fades_leave_the_clips_own_effects_alone() {
        let mut clips = vec![
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("video", 0, 2.0, 2.0, 0.0),
        ];
        clips[1].effects = vec![AppliedFilter::new("concat.mono")];
        clips[1].transition = spec("fade-black", 0.5);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        // The fade is the plan's, drawn over the treated picture; the
        // clip's effects are as they were.
        assert_eq!(clips[1].effects, vec![AppliedFilter::new("concat.mono")]);
        assert_eq!(clips[1].transition_shapes.len(), 1);
    }

    /// The crop and flips are the frame plan's, drawn before the clip's
    /// effects run over the picture; a clip with neither plans none.
    #[test]
    fn geometry_goes_to_the_plan() {
        let mut clips = [
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("video", 0, 2.0, 2.0, 0.0),
        ];
        clips[0].flip_h = true;
        clips[0].crop = Some([0.25, 0.0, 0.0, 0.5]);
        clips[1].flip_v = true;
        clips[1].effects = vec![AppliedFilter::new("concat.mono")];
        let planned = resolve::planned_geometry(&clips[0]).expect("planned");
        assert!(planned.flip_h && !planned.flip_v);
        assert_eq!(planned.crop, concat_render::Crop::of([0.25, 0.0, 0.0, 0.5]));
        let planned = resolve::planned_geometry(&clips[1]).expect("planned, effects or not");
        assert!(planned.flip_v);

        let untouched = clip("video", 0, 0.0, 2.0, 0.0);
        assert_eq!(resolve::planned_geometry(&untouched), None);
    }

    #[test]
    fn a_transition_with_no_adjacent_clip_is_orphaned_not_fatal() {
        let mut clips = vec![
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("video", 0, 5.0, 2.0, 0.0),
        ];
        clips[1].transition = spec("cross-fade", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[1].start, 5.0);
        assert_eq!(clips[1].video_fade_in, 0.0);
    }

    #[test]
    fn track_indices_are_doubled_for_everyone() {
        let mut clips = vec![
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("audio", 3, 0.0, 2.0, 0.0),
        ];
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[0].track, 0);
        assert_eq!(clips[1].track, 6);
    }

    /// No lane holds two pictures at one instant. Where two would, the
    /// engine draws only the one placed last (`clip_on_track_at`) and the
    /// other vanishes.
    fn assert_one_picture_per_lane(clips: &[ExportClip], case: &str) {
        for (n, one) in clips.iter().enumerate() {
            for other in &clips[n + 1..] {
                if one.track != other.track || !one.kind.is_visual() || !other.kind.is_visual() {
                    continue;
                }
                let shared = (one.start + one.duration).min(other.start + other.duration)
                    - one.start.max(other.start);
                assert!(
                    shared < 1e-9,
                    "{case}: lane {} holds two pictures at once for {shared} s",
                    one.track
                );
            }
        }
    }

    /// Two transitions in a row with a logo on the track above. The clip
    /// after the second cut was lifted one lane above a clip already lifted
    /// for the first, which is the logo's own lane, and one of the two
    /// vanished for the whole clip. Every clip of a chain now sits above the
    /// one it crosses from and beneath the track above.
    #[test]
    fn a_chain_of_transitions_stays_beneath_the_track_above() {
        for (first, second) in [
            ("concat.dissolve", "concat.whip-pan"),
            ("cross-fade", "cross-fade"),
            ("concat.zoom-blur-transition", "push"),
            ("wipe-left", "concat.dissolve"),
        ] {
            let case = format!("{first} then {second}");
            let mut clips = vec![
                clip("video", 0, 0.0, 4.0, 0.0),
                clip("video", 0, 4.0, 4.0, 2.0),
                clip("video", 0, 8.0, 4.0, 2.0),
                clip("image", 1, 0.0, 12.0, 0.0),
            ];
            for footage in &mut clips[..3] {
                footage.media_duration = Some(10.0);
            }
            clips[1].transition = spec(first, 1.0);
            clips[2].transition = spec(second, 1.0);
            let spans = resolve_transitions(&mut clips, FrameRate::THIRTY);

            let [a, b, c, logo] = [0, 1, 2, 3].map(|n| clips[n].track);
            assert!(
                a < b && b < c,
                "{case}: each clip sits above the one it crosses from: {a} {b} {c}"
            );
            assert!(
                c < logo,
                "{case}: the chain stays beneath the logo: {c} {logo}"
            );
            assert_one_picture_per_lane(&clips, &case);
            for span in &spans {
                assert!(span.to_track < logo, "{case}: a span on the logo's lane");
            }
        }
    }

    /// The cuts of a chain are resolved in time order, whatever order the
    /// clips are listed in. In list order, a third clip listed before the
    /// second was lifted before the second was, onto the lane the second
    /// then took.
    #[test]
    fn a_chain_resolves_the_same_whatever_order_its_clips_are_listed_in() {
        let chain = || {
            let mut clips = vec![
                clip("video", 0, 0.0, 4.0, 0.0),
                clip("video", 0, 4.0, 4.0, 2.0),
                clip("video", 0, 8.0, 4.0, 2.0),
            ];
            for footage in &mut clips {
                footage.media_duration = Some(10.0);
            }
            clips[1].transition = spec("concat.dissolve", 1.0);
            clips[2].transition = spec("concat.dissolve", 1.0);
            clips
        };
        let mut listed = chain();
        resolve_transitions(&mut listed, FrameRate::THIRTY);
        let mut backwards = chain();
        backwards.reverse();
        resolve_transitions(&mut backwards, FrameRate::THIRTY);
        assert_one_picture_per_lane(&backwards, "listed backwards");
        backwards.reverse();
        for (one, other) in listed.iter().zip(&backwards) {
            assert_eq!(
                (one.start, one.duration, one.track),
                (other.start, other.duration, other.track)
            );
        }
    }

    /// A long chain climbs a lane for every cut, and the tracks above are
    /// spread far enough apart to make room for it, in the order they were.
    #[test]
    fn the_lanes_spread_as_far_as_the_longest_chain_needs() {
        let mut clips: Vec<ExportClip> = (0..6)
            .map(|n| {
                let mut footage = clip("video", 0, 4.0 * n as f64, 4.0, 2.0);
                footage.media_duration = Some(10.0);
                if n > 0 {
                    footage.transition = spec("concat.dissolve", 1.0);
                }
                footage
            })
            .collect();
        clips.push(clip("image", 1, 0.0, 24.0, 0.0));
        clips.push(clip("image", 2, 0.0, 24.0, 0.0));
        resolve_transitions(&mut clips, FrameRate::THIRTY);

        let chain: Vec<usize> = clips[..6].iter().map(|footage| footage.track).collect();
        assert!(chain.windows(2).all(|pair| pair[0] < pair[1]), "{chain:?}");
        let (logo, title) = (clips[6].track, clips[7].track);
        assert!(chain[5] < logo && logo < title, "{chain:?} {logo} {title}");
        assert_one_picture_per_lane(&clips, "six clips, five cuts");
    }

    /// Transitions that never follow one another keep the lanes every
    /// project has had: doubled, each incoming clip on the odd lane above.
    #[test]
    fn single_transitions_keep_the_doubled_lanes() {
        let mut clips = cut_with_handles();
        clips[1].transition = spec("concat.dissolve", 1.0);
        clips.push(clip("image", 1, 0.0, 8.0, 0.0));
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!([clips[0].track, clips[1].track, clips[2].track], [0, 1, 2]);
    }

    #[test]
    fn an_unknown_transition_kind_renders_as_a_plain_cut() {
        let mut clips = vec![
            clip("video", 0, 0.0, 2.0, 0.0),
            clip("video", 0, 2.0, 2.0, 0.0),
        ];
        // A kind no build knows - the wipes are known now.
        clips[1].transition = spec("spiral", 1.0);
        resolve_transitions(&mut clips, FrameRate::THIRTY);
        assert_eq!(clips[1].start, 2.0);
        assert!(clips[1].transition_shapes.is_empty());
    }

    /// The dedicated worker accepts NV12 jobs as well as RGBA jobs and
    /// finishes the same container without changing frame order.
    #[test]
    fn encoder_worker_writes_nv12_jobs() {
        let path = std::env::temp_dir().join(format!(
            "aurora-export-nv12-worker-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let options = EncodeOptions {
            hardware: false,
            software_only: true,
            preset: "ultrafast".to_owned(),
            ..EncodeOptions::default()
        };
        let writer = match EncoderWriter::start(
            &path,
            64,
            48,
            FrameRate::THIRTY,
            &options,
            false,
            Signal::Sdr,
        ) {
            Ok(writer) => writer,
            Err(error) if std::env::var_os("CONCAT_REQUIRE_NV12").is_some() => {
                panic!("CI requires a software H.264 encoder for the NV12 worker test: {error}");
            }
            Err(_) => return, // FFmpeg without a software H.264 encoder.
        };
        assert!(writer.accepts_nv12(), "the software encoder takes planar 4:2:0");
        let mut rgba = Frame::black(64, 48);
        for y in 0..48u32 {
            for x in 0..64u32 {
                let at = ((y * 64 + x) * 4) as usize;
                rgba.pixels_mut()[at..at + 4]
                    .copy_from_slice(&[(x * 4) as u8, (y * 5) as u8, 128, 255]);
            }
        }
        let picture = concat_render::yuv::reference(&rgba, YuvRange::Limited)
            .expect("the frame converts to NV12");
        writer
            .write_drawn(0, Drawn::Nv12(picture))
            .expect("the worker accepts an NV12 job");
        writer.finish(1).expect("the worker writes the trailer");
        let info = concat_media::probe(&path).expect("the output probes");
        assert_eq!(info.video.expect("a video stream").width, 64);
        let _ = std::fs::remove_file(path);
    }

    /// The exported frame count is the timeline's own, not the f64 seconds'
    /// rounded whole. A clip's start and its duration are each rounded to the
    /// frame grid on the way into the timeline, and the sum rounded once
    /// disagrees a frame either side: half a frame under half a frame lost the
    /// last frame of the last clip - the engine drew to frame 301, the export
    /// stopped at 300 - and a pair that rounds down at both ends gained a
    /// black frame after everything ended.
    #[test]
    fn the_exported_frame_count_is_the_timelines_own() {
        let half = vec![clip("video", 0, 3.5 / 30.0, 296.5 / 30.0, 0.0)];
        let (end, frames) = timeline_extent(&half, FrameRate::THIRTY, 0.0);
        assert_eq!(end, Rational::new(301, 30));
        assert_eq!(frames, 301, "the last frame of the last clip is drawn");

        let down = vec![clip("video", 0, 3.4 / 30.0, 296.4 / 30.0, 0.0)];
        let (end, frames) = timeline_extent(&down, FrameRate::THIRTY, 0.0);
        assert_eq!(end, Rational::new(299, 30));
        assert_eq!(frames, 299, "no black frame past the end");
    }

#[cfg(test)]
mod warm_tests {
    use super::*;

    #[test]
    fn warming_keeps_one_compositor_for_every_later_preview() {
        if !warm_previews() {
            return; // no GPU on this machine: nothing to keep
        }
        assert!(previews_warmed(), "a warmed compositor is kept");
        // Asking again must not make a second device.
        assert!(warm_previews());
        assert!(HEADLESS.get().is_some_and(Option::is_some));
    }
}
