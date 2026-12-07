// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::*;

    #[test]
    fn a_font_file_names_its_family_and_anything_else_names_none() {
        let dir = std::env::temp_dir().join(format!("concat-text-fam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let font = dir.join("face.ttf");
        std::fs::write(&font, BUNDLED[0]).expect("written");
        assert_eq!(families_in(&font), vec![BUNDLED_FAMILY.to_owned()]);
        let words = dir.join("words.txt");
        std::fs::write(&words, b"not a font").expect("written");
        assert!(families_in(&words).is_empty());
        assert!(families_in(&dir.join("missing.otf")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_families_on_offer_are_sorted_once_each_and_include_the_bundled_face() {
        let families = Fonts::new().families();
        assert!(families.iter().any(|name| name == BUNDLED_FAMILY));
        let lowered: Vec<String> = families.iter().map(|name| name.to_lowercase()).collect();
        let mut sorted = lowered.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(
            lowered, sorted,
            "sorted without regard to case, and once each"
        );
    }

    fn style(content: &str) -> TitleStyle {
        TitleStyle {
            content: content.to_owned(),
            font_family: "\"No Such Family\"".to_owned(),
            font_size: 0.09,
            font_weight: 700.0,
            italic: false,
            underline: false,
            strikethrough: false,
            color: "#ffffff".to_owned(),
            align: Align::Center,
            stroke_width: 0.0,
            stroke_color: "#000000".to_owned(),
            shadow: true,
            background: String::new(),
            background_radius: 0.0135,
            background_padding_x: 0.0315,
            background_padding_y: 0.018,
            line_height: 1.2,
            tracking: 0.0,
            max_width: 0.0,
            max_height: 0.0,
            vertical: false,
            background_shape: PlateShape::Box,
            background_outline: String::new(),
            gradient: String::new(),
            runs: Vec::new(),
        }
    }

    /// A gradient runs the words from the fill at the top of the block to
    /// the second colour at the bottom.
    #[test]
    fn a_gradient_runs_the_words_top_to_bottom() {
        let fonts = Fonts::new();
        let style = TitleStyle {
            color: "#ff0000".to_owned(),
            gradient: "#0000ff".to_owned(),
            font_size: 0.4,
            ..style("H")
        };
        let out = render_frame(&fonts, &style, 400, 400).expect("paints");
        let opaque = |x: u32, y: u32| out.rgba[((y * out.width + x) * 4 + 3) as usize] == 255;
        // the painted rows, top to bottom
        let rows: Vec<u32> = (0..out.height)
            .filter(|&y| (0..out.width).any(|x| opaque(x, y)))
            .collect();
        let (first, last) = (rows[0], rows[rows.len() - 1]);
        // an opaque pixel's colour in the band of rows between two fractions of the letter
        let colour_in = |from: f32, to: f32| {
            let span = (last - first) as f32;
            let (a, b) = (first + (span * from) as u32, first + (span * to) as u32);
            (a..b)
                .flat_map(|y| (0..out.width).map(move |x| (x, y)))
                .find(|&(x, y)| opaque(x, y))
                .map(|(x, y)| {
                    let i = ((y * out.width + x) * 4) as usize;
                    (out.rgba[i], out.rgba[i + 1], out.rgba[i + 2])
                })
                .expect("a painted pixel")
        };
        let upper = colour_in(0.05, 0.25);
        let lower = colour_in(0.75, 0.95);
        assert!(upper.0 > upper.2, "the top is mostly the fill: {upper:?}");
        assert!(
            lower.2 > lower.0,
            "the bottom mostly the second colour: {lower:?}"
        );
    }

    /// A bubble rounder than a box grows the block to hold it, and paints
    /// beyond the box the words alone would have; a box plate does neither.
    #[test]
    fn a_bubble_grows_the_block_round_the_words() {
        let fonts = Fonts::new();
        let plated = |shape| TitleStyle {
            background: "#ffffffff".to_owned(),
            background_shape: shape,
            background_outline: "#000000ff".to_owned(),
            ..style("Bubble")
        };
        let boxed = render_frame(&fonts, &plated(PlateShape::Box), 640, 360).expect("paints");
        for shape in [
            PlateShape::Oval,
            PlateShape::Thought,
            PlateShape::Cloud,
            PlateShape::Burst,
        ] {
            let round = render_frame(&fonts, &plated(shape), 640, 360).expect("paints");
            assert!(round.block_width > boxed.block_width, "{shape:?}");
            assert!(round.block_height > boxed.block_height, "{shape:?}");
        }
        for shape in [PlateShape::Banner, PlateShape::Tag] {
            let long = render_frame(&fonts, &plated(shape), 640, 360).expect("paints");
            assert!(long.block_width > boxed.block_width, "{shape:?}");
            assert_eq!(long.block_height, boxed.block_height, "{shape:?}");
        }
        // a speech bubble's tail reaches below the box
        let lowest = |frame: &RenderedFrame| {
            (0..frame.height)
                .rev()
                .find(|&y| {
                    (0..frame.width)
                        .any(|x| frame.rgba[((y * frame.width + x) * 4 + 3) as usize] > 128)
                })
                .unwrap_or(0)
        };
        let speech = render_frame(&fonts, &plated(PlateShape::Speech), 640, 360).expect("paints");
        assert!(lowest(&speech) > lowest(&boxed) + 4);
        // the outline is dark at the box's edge, the fill light inside
        let at = |frame: &RenderedFrame, x: u32, y: u32| {
            frame.rgba[((y * frame.width + x) * 4) as usize]
        };
        let alpha = |frame: &RenderedFrame, x: u32, y: u32| {
            frame.rgba[((y * frame.width + x) * 4 + 3) as usize]
        };
        let edge_x = 320 - boxed.block_width / 2;
        assert!(at(&boxed, edge_x - 2, 180) < 80 && alpha(&boxed, edge_x - 2, 180) > 100);
        assert!(at(&boxed, edge_x + 3, 180) > 200);
    }

    /// A vertical title is the across one turned a quarter: as tall as the
    /// other is wide, its words reading down, and anchored by its top when
    /// left-aligned, as a left-aligned one across is by its left edge.
    #[test]
    fn a_vertical_title_reads_down_the_frame() {
        let fonts = Fonts::new();
        let across = render_frame(&fonts, &style("Sideways"), 640, 360).expect("paints");
        let down = render_frame(
            &fonts,
            &TitleStyle {
                vertical: true,
                ..style("Sideways")
            },
            640,
            360,
        )
        .expect("paints");
        assert!(across.block_width > across.block_height);
        assert!(down.block_height > down.block_width);
        assert!(down.block_height.abs_diff(across.block_width) <= 2);
        assert!(down.block_width.abs_diff(across.block_height) <= 2);
        assert_eq!((down.block_dx, down.block_dy), (0, 0));
        // the one word's box stands upright, about the block's height
        assert_eq!(down.words.len(), 1);
        assert!(down.words[0].height > down.words[0].width);
        // painted pixels span more rows than columns
        let (mut top, mut bottom, mut left, mut right) = (u32::MAX, 0, u32::MAX, 0);
        for y in 0..down.height {
            for x in 0..down.width {
                if down.rgba[((y * down.width + x) * 4 + 3) as usize] > 128 {
                    top = top.min(y);
                    bottom = bottom.max(y);
                    left = left.min(x);
                    right = right.max(x);
                }
            }
        }
        assert!(
            bottom - top > right - left,
            "{top}..{bottom} x {left}..{right}"
        );
        let topped = render_frame(
            &fonts,
            &TitleStyle {
                vertical: true,
                align: Align::Left,
                ..style("Sideways")
            },
            640,
            360,
        )
        .expect("paints");
        assert_eq!(topped.block_dx, 0);
        assert!((topped.block_dy as u32).abs_diff(topped.block_height / 2) <= 1);
    }

    /// An underline is painted with the words: the underlined title reaches
    /// lower than the plain one.
    #[test]
    fn an_underline_reaches_below_the_words() {
        let fonts = Fonts::new();
        let plain = render_frame(&fonts, &style("Under"), 640, 360).expect("paints");
        let underlined = render_frame(
            &fonts,
            &TitleStyle {
                underline: true,
                ..style("Under")
            },
            640,
            360,
        )
        .expect("paints");
        let lowest = |frame: &RenderedFrame| -> u32 {
            (0..frame.height)
                .rev()
                .find(|&y| {
                    (0..frame.width)
                        .any(|x| frame.rgba[((y * frame.width + x) * 4 + 3) as usize] > 128)
                })
                .unwrap_or(0)
        };
        assert!(
            lowest(&underlined) > lowest(&plain),
            "{} vs {}",
            lowest(&underlined),
            lowest(&plain)
        );
    }


    #[test]
    fn decorations_change_pixels_without_moving_the_text() {
        let fonts = Fonts::new();
        let plain = style("First line\nSecond line");
        let base = render_frame(&fonts, &plain, 640, 360).unwrap();
        for (underline, strikethrough) in [(true, false), (false, true), (true, true)] {
            let decorated = TitleStyle {
                underline,
                strikethrough,
                ..plain.clone()
            };
            let painted = render_frame(&fonts, &decorated, 640, 360).unwrap();
            assert_ne!(painted.rgba, base.rgba);
            assert_eq!(painted.words, base.words);
            assert_eq!(painted.block_width, base.block_width);
            assert_eq!(painted.block_height, base.block_height);
            // The PNG export path and live preview share the same painter.
            let exported = render(&fonts, &decorated, 640, 360).unwrap();
            assert_eq!(exported.words, painted.words);
        }
    }

    /// How many of the canvas's pixels inside `word` pass `test`, read
    /// straight from the RGBA, only those mostly opaque.
    fn pixels_in(
        frame: &RenderedFrame,
        word: WordRect,
        test: impl Fn(u8, u8, u8) -> bool,
    ) -> usize {
        let mut count = 0;
        for y in word.y.max(0)..(word.y + word.height as i32).min(frame.height as i32) {
            for x in word.x.max(0)..(word.x + word.width as i32).min(frame.width as i32) {
                let at = (y as usize * frame.width as usize + x as usize) * 4;
                let px = &frame.rgba[at..at + 4];
                if px[3] > 200 && test(px[0], px[1], px[2]) {
                    count += 1;
                }
            }
        }
        count
    }

    fn is_white(r: u8, g: u8, b: u8) -> bool {
        r > 200 && g > 200 && b > 200
    }

    /// "Make" in red, "this" in the title's white: each word is painted in
    /// its own colour, and only its own.
    #[test]
    fn a_coloured_run_paints_its_words_and_only_its_words() {
        let fonts = Fonts::new();
        let mut styled = style("Make this");
        styled.shadow = false;
        styled.runs = vec![TitleRun {
            start: 0,
            end: 4,
            color: Some("#ff0000".into()),
            ..TitleRun::default()
        }];
        let frame = render_frame(&fonts, &styled, 640, 360).expect("renders");
        assert_eq!(frame.words.len(), 2);
        let (make, this) = (frame.words[0], frame.words[1]);
        assert!(pixels_in(&frame, make, is_red) > 50, "the run is red");
        assert_eq!(pixels_in(&frame, make, is_white), 0, "and nothing else");
        assert!(
            pixels_in(&frame, this, is_white) > 50,
            "its neighbour is white"
        );
        assert_eq!(pixels_in(&frame, this, is_red), 0, "and not red");
        // A colour moves no word: the boxes are the title's in one look.
        styled.runs.clear();
        let plain = render_frame(&fonts, &styled, 640, 360).expect("renders");
        assert_eq!(plain.words, frame.words);
        assert_eq!(
            (plain.block_width, plain.block_height),
            (frame.block_width, frame.block_height)
        );
    }

    /// A word twice the size is twice as wide and makes its line taller:
    /// the block grows to hold it and the next line moves down.
    #[test]
    fn a_bigger_run_is_bigger_and_its_line_is_taller() {
        let fonts = Fonts::new();
        let plain = style("big word\nnext");
        let mut styled = plain.clone();
        styled.runs = vec![TitleRun {
            start: 0,
            end: 3,
            font_scale: Some(2.0),
            ..TitleRun::default()
        }];
        let before = render_frame(&fonts, &plain, 640, 360).expect("renders");
        let after = render_frame(&fonts, &styled, 640, 360).expect("renders");
        let ratio = after.words[0].width as f32 / before.words[0].width as f32;
        assert!((1.8..2.2).contains(&ratio), "twice as wide: {ratio}");
        assert!(
            after.words[0].height > before.words[0].height,
            "its line stands taller"
        );
        assert_eq!(after.words[1].width, before.words[1].width, "word is not");
        assert!(after.block_height > before.block_height);
        let gap = |frame: &RenderedFrame| frame.words[2].y - frame.words[0].y;
        assert!(gap(&after) > gap(&before), "the next line moved down");
    }

    /// An underline on one word is ruled under that word alone, and a
    /// bold run is set in the heavier face: wider, with more ink.
    #[test]
    fn a_runs_rule_and_weight_stay_on_its_words() {
        let fonts = Fonts::new();
        let mut plain = style("ruled plain");
        plain.font_family = BUNDLED_FAMILY.to_owned();
        plain.font_weight = 400.0;
        plain.shadow = false;
        let mut styled = plain.clone();
        styled.runs = vec![TitleRun {
            start: 0,
            end: 5,
            underline: Some(true),
            ..TitleRun::default()
        }];
        // Full HD: at 360 lines a rule is a pixel thick and never solid.
        let before = render_frame(&fonts, &plain, 1920, 1080).expect("renders");
        let after = render_frame(&fonts, &styled, 1920, 1080).expect("renders");
        let ink =
            |frame: &RenderedFrame, word: usize| pixels_in(frame, frame.words[word], is_white);
        assert!(ink(&after, 0) > ink(&before, 0), "the run gained its rule");
        assert_eq!(ink(&after, 1), ink(&before, 1), "its neighbour did not");

        styled.runs = vec![TitleRun {
            start: 0,
            end: 5,
            font_weight: Some(800.0),
            ..TitleRun::default()
        }];
        let bold = render_frame(&fonts, &styled, 1920, 1080).expect("renders");
        assert!(ink(&bold, 0) > ink(&before, 0), "a heavier face, more ink");
        assert!(bold.words[0].width > before.words[0].width, "and wider");
        // Its neighbour is the same word, moved along by however much
        // wider the bold one is: only its edges land on other pixels.
        assert_eq!(bold.words[1].width, before.words[1].width);
        let (moved, still) = (ink(&bold, 1) as f32, ink(&before, 1) as f32);
        assert!(
            (moved / still - 1.0).abs() < 0.03,
            "{moved} against {still}"
        );
    }

    /// Runs count characters, not bytes: a run over "été" covers those
    /// three letters, accents and all.
    #[test]
    fn a_run_counts_characters() {
        let fonts = Fonts::new();
        let mut styled = style("été ici");
        styled.shadow = false;
        styled.runs = vec![TitleRun {
            start: 0,
            end: 3,
            color: Some("#ff0000".into()),
            ..TitleRun::default()
        }];
        let frame = render_frame(&fonts, &styled, 640, 360).expect("renders");
        assert!(pixels_in(&frame, frame.words[0], is_red) > 30);
        assert_eq!(pixels_in(&frame, frame.words[0], is_white), 0);
        assert_eq!(pixels_in(&frame, frame.words[1], is_red), 0);
    }

    /// A limit narrower than the words wraps them: the block comes out no
    /// wider than the limit and taller than the one-line block.
    #[test]
    fn a_width_limit_wraps_words_onto_more_lines() {
        let fonts = Fonts::new();
        let one = render(&fonts, &style("one two three four five six"), 640, 360).expect("renders");
        let mut narrow = style("one two three four five six");
        narrow.max_width = 0.3;
        let wrapped = render(&fonts, &narrow, 640, 360).expect("renders");
        assert!(
            one.block_width > wrapped.block_width,
            "{} vs {}",
            one.block_width,
            wrapped.block_width
        );
        assert!(
            wrapped.block_width <= (0.3 * 640.0) as u32 + 1,
            "{}",
            wrapped.block_width
        );
        assert!(wrapped.block_height > one.block_height);
        // and a word no line can hold still gets a line, uncut
        let mut tiny = style("unbreakable");
        tiny.max_width = 0.01;
        let rendered = render(&fonts, &tiny, 640, 360).expect("renders");
        assert!(rendered.block_width > 7);
    }

    /// A title with no box of its own wraps at the frame's edge rather than
    /// running off it: the block is never wider than the frame, and a block
    /// anchored at the centre and growing one way never wider than half.
    #[test]
    fn a_title_without_a_box_wraps_at_the_frames_edge() {
        let fonts = Fonts::new();
        let long = "the quick brown fox jumps over the lazy dog again and again and again";
        let short = render(&fonts, &style("fox"), 640, 360).expect("renders");
        let centred = render(&fonts, &style(long), 640, 360).expect("renders");
        assert!(centred.block_width <= 640, "{}", centred.block_width);
        assert!(
            centred.block_height > short.block_height,
            "{} vs {}",
            centred.block_height,
            short.block_height
        );
        let mut left = style(long);
        left.align = Align::Left;
        let left = render(&fonts, &left, 640, 360).expect("renders");
        assert!(left.block_width <= 320, "{}", left.block_width);
        // The plate's air counts: the plate stays on the canvas too.
        let mut plated = style(long);
        plated.background = "#000000".to_owned();
        let plated = render(&fonts, &plated, 640, 360).expect("renders");
        assert!(plated.block_width <= 640, "{}", plated.block_width);
    }

    /// Every word gets a box, in reading order, left to right on a line and
    /// top to bottom across lines that wrap - what a per-word reveal keys
    /// off without knowing what a word is.
    #[test]
    fn every_word_gets_a_box_in_reading_order() {
        let fonts = Fonts::new();
        let out = render(&fonts, &style("one two three"), 640, 360).expect("renders");
        assert_eq!(out.words.len(), 3, "{:?}", out.words);
        assert!(out.words[0].x < out.words[1].x);
        assert!(out.words[1].x < out.words[2].x);
        for word in &out.words {
            assert!(word.width > 0 && word.height > 0, "{word:?}");
        }

        let mut narrow = style("one two three four five six");
        narrow.max_width = 0.3;
        let wrapped = render(&fonts, &narrow, 640, 360).expect("renders");
        assert_eq!(wrapped.words.len(), 6, "{:?}", wrapped.words);
        // A later word on a lower line sits strictly below an earlier one.
        let last_row_y = wrapped.words.last().expect("six words").y;
        let first_row_y = wrapped.words.first().expect("six words").y;
        assert!(last_row_y > first_row_y, "{last_row_y} vs {first_row_y}");
    }

    fn opaque_pixels(png: &[u8]) -> usize {
        let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
        pixmap.pixels().iter().filter(|p| p.alpha() > 0).count()
    }

    /// The leftmost and rightmost columns holding any paint.
    fn painted_span(png: &[u8]) -> (u32, u32) {
        let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
        let width = pixmap.width();
        let mut left = width;
        let mut right = 0;
        for (index, pixel) in pixmap.pixels().iter().enumerate() {
            if pixel.alpha() > 0 {
                let x = index as u32 % width;
                left = left.min(x);
                right = right.max(x);
            }
        }
        (left, right)
    }

    /// The topmost and bottommost rows holding any paint.
    fn painted_rows(png: &[u8]) -> (u32, u32) {
        let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
        let width = pixmap.width();
        let mut top = pixmap.height();
        let mut bottom = 0;
        for (index, pixel) in pixmap.pixels().iter().enumerate() {
            if pixel.alpha() > 0 {
                let y = index as u32 / width;
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
        (top, bottom)
    }

    // ── the box: https://github.com/jub0t/Concat/issues/119 ──

    /// A box sized by the style is exactly that size, plate and all, and
    /// the words sit centred inside it.
    #[test]
    fn a_sized_box_is_exactly_that_size_with_the_words_centred_in_it() {
        let fonts = Fonts::new();
        let mut plated = style("hi");
        plated.max_width = 0.5;
        plated.max_height = 0.4;
        plated.background = "#000000ff".to_owned();
        plated.shadow = false;
        let rendered = render(&fonts, &plated, 640, 360).expect("renders");
        assert_eq!((rendered.block_width, rendered.block_height), (320, 144));
        // The plate is the box: half the frame wide, centred, no air added.
        let (left, right) = painted_span(&rendered.png);
        assert_eq!((left, right), (160, 479), "the plate's columns");
        let (top, bottom) = painted_rows(&rendered.png);
        assert_eq!((top, bottom), (108, 251), "the plate's rows");

        // Without the plate the box is the same size, and the words are in
        // the middle of it: narrower than it, and centred on its centre.
        let mut bare = plated.clone();
        bare.background = String::new();
        let rendered = render(&fonts, &bare, 640, 360).expect("renders");
        assert_eq!((rendered.block_width, rendered.block_height), (320, 144));
        let (left, right) = painted_span(&rendered.png);
        assert!(
            left > 160 && right < 479,
            "{left}..{right} is inside the box"
        );
        let (top, bottom) = painted_rows(&rendered.png);
        let middle = f64::from(top + bottom) / 2.0;
        assert!(
            (middle - 180.0).abs() < 8.0,
            "the words are centred in the box: rows {top}..{bottom}"
        );
        assert!(top > 108 && bottom < 251, "and inside it");
    }

    /// The plate's corners follow the style's radius: square at zero, and
    /// at a large radius the corner pixel is clear while the edge between
    /// the corners is still painted.
    #[test]
    fn the_plates_corners_follow_the_radius() {
        let fonts = Fonts::new();
        let mut square = style("hi");
        square.max_width = 0.5;
        square.max_height = 0.4;
        square.background = "#000000ff".to_owned();
        square.shadow = false;
        square.background_radius = 0.0;
        // The plate spans columns 160..=479 and rows 108..=251, as the
        // sized-box test pins down: one pixel in from its top-left corner,
        // and one pixel in from the middle of its top edge.
        let probe = |png: &[u8]| {
            let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
            let at = |x: u32, y: u32| pixmap.pixel(x, y).map(|p| p.alpha()).unwrap_or(0);
            (at(161, 109), at(320, 109))
        };
        let rendered = render(&fonts, &square, 640, 360).expect("renders");
        assert_eq!(
            probe(&rendered.png),
            (255, 255),
            "square corners are painted"
        );

        let mut round = square.clone();
        round.background_radius = 0.1;
        let rendered = render(&fonts, &round, 640, 360).expect("renders");
        let (corner, edge) = probe(&rendered.png);
        assert_eq!(corner, 0, "a rounded corner is clear");
        assert_eq!(edge, 255, "and the edge between the corners is painted");

        // And the corner is a circular arc. Its radius is 36 pixels, so
        // the top-left arc is centred on (196, 144): the pixel at (169,
        // 117) is a pixel and a half outside it, and (171, 119) a pixel
        // and a half inside. The parabola the corners once were passed
        // through the first of those and painted it.
        let pixmap = Pixmap::decode_png(&rendered.png).expect("our own PNG decodes");
        let at = |x: u32, y: u32| pixmap.pixel(x, y).map(|p| p.alpha()).unwrap_or(0);
        assert!(at(169, 117) < 32, "outside the arc: {}", at(169, 117));
        assert_eq!(at(171, 119), 255, "inside the arc");
    }

    /// The plate's air follows the style's padding: the block is the words
    /// plus twice the padding on each axis the words size, and a padding of
    /// nothing is a plate that hugs them.
    #[test]
    fn the_plates_air_follows_the_padding() {
        let fonts = Fonts::new();
        let mut hugging = style("hi");
        hugging.background = "#000000ff".to_owned();
        hugging.shadow = false;
        hugging.background_padding_x = 0.0;
        hugging.background_padding_y = 0.0;
        let tight = render(&fonts, &hugging, 640, 360).expect("renders");

        let mut roomy = hugging.clone();
        roomy.background_padding_x = 0.1;
        roomy.background_padding_y = 0.05;
        let wide = render(&fonts, &roomy, 640, 360).expect("renders");
        // 10 % of 360 either side, and 5 % above and below.
        assert_eq!(
            wide.block_width,
            tight.block_width + 72,
            "the air either side"
        );
        assert_eq!(
            wide.block_height,
            tight.block_height + 36,
            "the air above and below"
        );
    }

    /// A box narrower or shorter than the words grows to hold them: a word
    /// no line can hold is never cut, and never overflows the plate.
    #[test]
    fn a_box_smaller_than_the_words_grows_to_hold_them() {
        let fonts = Fonts::new();
        let mut tiny = style("unbreakable");
        tiny.max_width = 0.01;
        tiny.max_height = 0.01;
        tiny.background = "#000000ff".to_owned();
        tiny.shadow = false;
        let rendered = render(&fonts, &tiny, 640, 360).expect("renders");
        assert!(rendered.block_width > 6, "{}", rendered.block_width);
        assert!(rendered.block_height > 4, "{}", rendered.block_height);
        let (left, right) = painted_span(&rendered.png);
        assert!(
            right - left <= rendered.block_width,
            "nothing paints outside the box: {left}..{right} in {}",
            rendered.block_width
        );
    }

    /// A left-aligned box keeps its left edge on the anchor whatever its
    /// width, and a right-aligned one its right edge: sizing the box must
    /// not walk the words.
    #[test]
    fn a_sized_box_keeps_its_anchored_edge() {
        let fonts = Fonts::new();
        for (align, dx) in [(Align::Left, 160), (Align::Right, -160)] {
            let mut sized = style("hi");
            sized.align = align;
            sized.max_width = 0.5;
            sized.shadow = false;
            let rendered = render(&fonts, &sized, 640, 360).expect("renders");
            assert_eq!(rendered.block_width, 320);
            assert_eq!(rendered.block_dx, dx, "{align:?}");
            let (left, right) = painted_span(&rendered.png);
            match align {
                Align::Left => assert!(left >= 320 && right < 640, "{left}..{right}"),
                _ => assert!(right <= 320 && left > 0, "{left}..{right}"),
            }
        }
    }

    #[test]
    fn colours_parse_both_lengths() {
        assert_eq!(colour("#ff0000"), Some(Color::from_rgba8(255, 0, 0, 255)));
        assert_eq!(colour("#00ff0080"), Some(Color::from_rgba8(0, 255, 0, 128)));
        assert_eq!(colour(""), None);
        assert_eq!(colour("red"), None);
    }

    /// The bundled face answers by name at every weight the interface uses,
    /// upright and italic, and a document that names a retired face gets it
    /// too rather than whatever the system has.
    #[test]
    fn the_bundled_face_is_always_there_and_the_retired_names_reach_it() {
        let fonts = Fonts::new();
        let style = |family: &str, weight: f64, italic: bool| TitleStyle {
            font_family: family.to_owned(),
            font_weight: weight,
            italic,
            ..style("words")
        };
        for weight in [400.0, 500.0, 600.0, 700.0] {
            fonts
                .pick(&style(BUNDLED_FAMILY, weight, false))
                .unwrap_or_else(|_| panic!("{BUNDLED_FAMILY} at {weight}"));
        }
        fonts
            .pick(&style(BUNDLED_FAMILY, 400.0, true))
            .expect("the italic");
        let bundled = fonts
            .pick(&style(BUNDLED_FAMILY, 700.0, false))
            .expect("bold");
        for retired in RETIRED {
            let picked = fonts.pick(&style(retired, 700.0, false)).expect("a face");
            assert_eq!(picked, bundled, "{retired} is painted in the bundled face");
        }
        let quoted = fonts
            .pick(&style("\"Hanken Grotesk\"", 700.0, false))
            .expect("quotes stripped");
        assert_eq!(quoted, bundled);
    }

    /// A missing family falls back to a system face and still paints words.
    #[test]
    fn a_title_paints_something_with_a_fallback_face() {
        let fonts = Fonts::new();
        let out = render(&fonts, &style("Hello"), 640, 360).expect("renders");
        assert_eq!((out.width, out.height), (640, 360));
        assert!(out.block_width > 0 && out.block_height > 0);
        assert!(out.block_width < 640);
        assert!(opaque_pixels(&out.png) > 100);
    }

    /// A caption in any language the app speaks draws its words with the
    /// bundled faces alone, as on a phone whose fonts lend nothing: every
    /// character lands on a face that has a glyph for it, never on a box.
    #[test]
    fn every_language_the_app_speaks_draws_without_the_machines_fonts() {
        let fonts = Fonts::with_system(false);
        let lines = [
            ("Thai", "สวัสดีครับ ยินดีต้อนรับสู่คำบรรยาย"),
            ("Arabic", "مرحبا بك في الترجمة"),
            ("Persian", "سلام، به زیرنویس خوش آمدید"),
            ("Urdu", "خوش آمدید، یہ سب ٹائٹل ہے"),
            ("Hebrew", "שלום, ברוכים הבאים לכתוביות"),
            ("Hindi", "नमस्ते, उपशीर्षक में आपका स्वागत है"),
            ("Bengali", "হ্যালো, সাবটাইটেলে স্বাগতম"),
            ("Korean", "안녕하세요, 자막에 오신 것을 환영합니다"),
            ("Simplified Chinese", "你好，欢迎使用字幕"),
            ("Traditional Chinese", "你好，歡迎使用字幕"),
            ("Japanese", "こんにちは、字幕へようこそ。カタカナ"),
            ("Russian", "Привет, добро пожаловать в субтитры"),
            ("Ukrainian", "Привіт, ласкаво просимо до субтитрів ґ є ї"),
            ("Vietnamese", "Xin chào, chào mừng đến với phụ đề ữ ỵ ẫ"),
            ("Turkish", "Merhaba, altyazılara hoş geldiniz İ ğ ş"),
            ("Polish", "Cześć, witaj w napisach ą ę ł ż ź"),
            ("Croatian", "Bok, dobrodošli u titlove č ć đ š ž"),
            ("German", "Grüß dich, willkommen bei den Untertiteln ß"),
            ("Greek", "Γεια σας, καλώς ήρθατε στους υπότιτλους"),
        ];
        let mut boxes = Vec::new();
        for (language, line) in lines {
            let casting = fonts.cast(&style(line)).expect("casts");
            let faces: Vec<_> = casting
                .faces
                .iter()
                .map(|(data, index)| {
                    ttf_parser::Face::parse((**data).as_ref(), *index).expect("parses")
                })
                .collect();
            for (at, ch) in line.char_indices() {
                if ch.is_whitespace() || joins(ch) {
                    continue;
                }
                let face = &faces[casting.paragraphs[0][at]];
                if face.glyph_index(ch).is_none() {
                    boxes.push(format!("{language}: {ch:?} (U+{:04X})", ch as u32));
                }
            }
        }
        assert!(boxes.is_empty(), "drawn as boxes:\n{}", boxes.join("\n"));
    }

    /// Left-aligned words start at the anchor and run right; right-aligned
    /// ones end there; centred ones straddle it. Growing the words moves
    /// only the far edge.
    #[test]
    fn alignment_anchors_the_block_on_its_edge() {
        let fonts = Fonts::new();
        let (width, height) = (640, 360);
        let centre = width / 2;
        // The shadow reaches a hair past the words to the right and below;
        // this is that hair, generously.
        let slack = 4;

        let mut left = style("Hello");
        left.align = Align::Left;
        left.shadow = false;
        let out = render(&fonts, &left, width, height).expect("renders");
        let (first, _) = painted_span(&out.png);
        assert!(
            first + slack >= centre,
            "left-aligned words start at {first}, left of the anchor"
        );
        assert!(out.block_dx > 0);
        assert!((out.block_dx as u32).abs_diff(out.block_width / 2) <= 1);
        // More words: the left edge stays, the block grows rightwards.
        let mut longer = left.clone();
        longer.content = "Hello there".to_owned();
        let more = render(&fonts, &longer, width, height).expect("renders");
        let (again, _) = painted_span(&more.png);
        assert!(
            again.abs_diff(first) <= 1,
            "the left edge moved from {first} to {again}"
        );
        assert!(more.block_width > out.block_width);

        let mut right = style("Hello");
        right.align = Align::Right;
        right.shadow = false;
        let out = render(&fonts, &right, width, height).expect("renders");
        let (_, last) = painted_span(&out.png);
        assert!(
            last <= centre + slack,
            "right-aligned words end at {last}, right of the anchor"
        );
        assert!(out.block_dx < 0);

        let out = render(&fonts, &style("Hello"), width, height).expect("renders");
        let (first, last) = painted_span(&out.png);
        assert!(first < centre && last > centre);
        assert_eq!(out.block_dx, 0);
    }

    /// A sized box wider than half the canvas, aligned to an edge, would
    /// start at the anchor and run off the canvas: its words were cut where
    /// a centred one's were not. It slides back in whole.
    #[test]
    fn a_wide_box_aligned_to_an_edge_stays_on_the_canvas() {
        let fonts = Fonts::new();
        let (width, height) = (640, 360);
        for align in [Align::Left, Align::Right] {
            let mut wide = style("Escorpio - Casa 6 and Capricornio Cazimi");
            wide.align = align;
            wide.shadow = false;
            wide.max_width = 0.8;
            let out = render(&fonts, &wide, width, height).expect("renders");
            assert!(!out.words.is_empty(), "{align:?}");
            for word in &out.words {
                assert!(
                    word.x >= 0 && word.x as u32 + word.width <= width,
                    "{align:?}: a word at {}..{} leaves the {width}-wide canvas",
                    word.x,
                    word.x as u32 + word.width
                );
            }
            let half = out.block_width as i32 / 2;
            let centre = width as i32 / 2 + out.block_dx;
            assert!(
                centre - half >= -1 && centre + half <= width as i32 + 1,
                "{align:?}"
            );
        }
    }

    /// Whether any paint touches the canvas's outermost column or row: ink
    /// that reached the edge, and so was cut there.
    fn touches_an_edge(png: &[u8]) -> bool {
        let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
        let (width, height) = (pixmap.width(), pixmap.height());
        pixmap.pixels().iter().enumerate().any(|(index, pixel)| {
            let (x, y) = (index as u32 % width, index as u32 / width);
            pixel.alpha() > 0 && (x == 0 || y == 0 || x == width - 1 || y == height - 1)
        })
    }

    /// A title inside the frame is painted on the frame, as every title
    /// was: nothing about it changes for the canvas being able to grow.
    #[test]
    fn a_title_inside_the_frame_is_painted_on_the_frame() {
        let fonts = Fonts::new();
        let mut outlined = style("Your text");
        outlined.stroke_width = 0.01;
        outlined.background = "#000000".to_owned();
        let out = render(&fonts, &outlined, 640, 360).expect("renders");
        assert_eq!((out.width, out.height), (640, 360));
        assert_eq!(out.overscan, 1.0);
        assert!(!touches_an_edge(&out.png));
    }

    /// The situations that cut a title's sides off - its box pulled wider
    /// than the frame with the side grips, a word too long for any line, a
    /// line as wide as the frame with an outline, a shadow and an italic's
    /// lean past its last letter - all paint whole: the canvas grows by
    /// the same margin either side, so nothing reaches its edge and its
    /// centre is still the frame's. Scaled down, moved or turned, such a
    /// title showed the cut as a straight edge through its plate or its
    /// letters.
    #[test]
    fn ink_past_the_frame_grows_the_canvas_rather_than_being_cut() {
        let fonts = Fonts::new();
        let (width, height) = (640_u32, 360_u32);
        let mut boxed = style("a box wider than the frame");
        boxed.background = "#2040a0".to_owned();
        boxed.max_width = 1.6;
        let mut long = style("Unbelievably");
        long.font_family = BUNDLED_FAMILY.to_owned();
        long.font_size = 0.4;
        long.stroke_width = 0.02;
        // A word sized so its letters' advances fill the frame but for two
        // pixels a side: its outline, shadow and lean run past the edge.
        let mut edge = style("Overhang");
        edge.font_family = BUNDLED_FAMILY.to_owned();
        edge.italic = true;
        edge.shadow = false;
        let natural = render(&fonts, &edge, width, height).expect("renders");
        edge.font_size *= f64::from(width - 4) / f64::from(natural.block_width);
        let fitted = render(&fonts, &edge, width, height).expect("renders");
        assert!(
            fitted.block_width <= width && fitted.block_width >= width - 8,
            "{}",
            fitted.block_width
        );
        edge.shadow = true;
        edge.stroke_width = 0.02;
        let mut left = boxed.clone();
        left.align = Align::Left;
        for (name, title) in [
            ("box", boxed),
            ("word", long),
            ("edge", edge),
            ("left", left),
        ] {
            let out = render(&fonts, &title, width, height).expect("renders");
            assert!(out.width > width, "{name}: {} wide", out.width);
            assert_eq!(
                (out.width - width) % 2,
                0,
                "{name}: the same margin either side"
            );
            assert_eq!((out.height - height) % 2, 0, "{name}");
            let expected = (f64::from(out.width) / f64::from(width))
                .max(f64::from(out.height) / f64::from(height));
            assert_eq!(out.overscan, expected, "{name}");
            assert!(!touches_an_edge(&out.png), "{name}: ink was cut");
            for word in &out.words {
                assert!(
                    word.x >= 0 && word.x as u32 + word.width <= out.width,
                    "{name}: a word at {} leaves the canvas",
                    word.x
                );
            }
            // The live painting is the same canvas, pixel for pixel.
            let live = render_frame(&fonts, &title, width, height).expect("renders");
            assert_eq!((live.width, live.height), (out.width, out.height), "{name}");
            assert_eq!(live.words, out.words, "{name}");
        }
    }

    /// A box wider than the frame keeps its plate whole and centred on
    /// the canvas: the canvas's centre is still where the clip's is.
    #[test]
    fn a_box_wider_than_the_frame_is_centred_on_the_grown_canvas() {
        let fonts = Fonts::new();
        let mut boxed = style("wide");
        boxed.background = "#2040a0".to_owned();
        boxed.shadow = false;
        boxed.max_width = 1.5;
        let out = render(&fonts, &boxed, 640, 360).expect("renders");
        assert_eq!(out.block_width, 960);
        assert_eq!(out.block_dx, 0);
        let (left, right) = painted_span(&out.png);
        let middle = (left + right) as f32 / 2.0;
        assert!(
            (middle - out.width as f32 / 2.0).abs() <= 1.0,
            "{left}..{right} in {}",
            out.width
        );
        assert!(right - left + 1 >= 959, "the plate whole: {left}..{right}");
    }

    // ── scripts the style's face lacks ──

    /// A character the style's face has no glyph for is set in a face that
    /// can draw it, when the machine has one - not in the style's .notdef
    /// box. Skipped on a machine with no face for it.
    #[test]
    fn a_character_the_face_lacks_is_borrowed_from_one_that_has_it() {
        let fonts = Fonts::new();
        let mut han = style("漢字 and words");
        han.font_family = BUNDLED_FAMILY.to_owned();
        let casting = fonts.cast(&han).expect("casts");
        let face_of = &casting.paragraphs[0];
        // The Latin stays in the style's face.
        assert_eq!(face_of[han.content.find('a').expect("an a")], 0);
        if casting.faces.len() == 1 {
            eprintln!("no face on this machine draws 漢; skipped");
            return;
        }
        let (data, index) = &casting.faces[face_of[0]];
        let lent = ttf_parser::Face::parse((**data).as_ref(), *index).expect("parses");
        assert!(draws(&lent, '漢').is_some() && draws(&lent, '字').is_some());
        assert_eq!(face_of[0], face_of['漢'.len_utf8()], "one face for the run");
    }

    /// A combining mark is set in the face of the character it sits on,
    /// whichever face that is, so the two are shaped together.
    #[test]
    fn a_mark_is_set_with_what_it_marks() {
        let fonts = Fonts::new();
        let content = "漢\u{301}e\u{301}";
        let casting = fonts.cast(&style(content)).expect("casts");
        let face_of = &casting.paragraphs[0];
        let mark = '漢'.len_utf8();
        assert_eq!(face_of[mark], face_of[0]);
        let second = mark + '\u{301}'.len_utf8() + 1;
        assert_eq!(face_of[second], face_of[second - 1]);
    }

    /// Right-to-left words are laid right to left: the first read is the
    /// rightmost. The order holds whatever face draws them.
    #[test]
    fn right_to_left_words_run_right_to_left() {
        let fonts = Fonts::new();
        let out = render(&fonts, &style("שלום עולם"), 640, 360).expect("renders");
        assert_eq!(out.words.len(), 2, "{:?}", out.words);
        assert!(
            out.words[0].x > out.words[1].x,
            "the first word read is on the right: {:?}",
            out.words
        );
    }

    /// A script without spaces still wraps under a width limit, between its
    /// characters, and each character is a word of its own.
    #[test]
    fn a_script_without_spaces_wraps_between_its_characters() {
        let fonts = Fonts::new();
        let content = "漢字漢字漢字漢字漢字漢字";
        let one = render(&fonts, &style(content), 640, 360).expect("renders");
        let mut narrow = style(content);
        narrow.max_width = 0.2;
        let wrapped = render(&fonts, &narrow, 640, 360).expect("renders");
        assert!(wrapped.block_height > one.block_height, "it wrapped");
        assert_eq!(wrapped.words.len(), content.chars().count());
    }

    /// A line separator inside a paragraph breaks the line.
    #[test]
    fn a_line_separator_breaks_the_line() {
        let fonts = Fonts::new();
        let one = render(&fonts, &style("One Two"), 640, 360).expect("renders");
        let two = render(&fonts, &style("One\u{2028}Two"), 640, 360).expect("renders");
        assert!(two.block_height > one.block_height);
        assert!(two.block_width < one.block_width);
    }

    /// The canvas is the frame; the block is not.
    #[test]
    fn empty_content_is_an_empty_canvas() {
        let fonts = Fonts::new();
        let out = render(&fonts, &style(""), 320, 180).expect("renders");
        assert_eq!((out.block_width, out.block_height), (0, 0));
        assert_eq!(opaque_pixels(&out.png), 0);
    }

    /// More lines, taller block; a plate grows it further.
    #[test]
    fn lines_and_plates_grow_the_block() {
        let fonts = Fonts::new();
        let one = render(&fonts, &style("One"), 640, 360).expect("renders");
        let two = render(&fonts, &style("One\nTwo"), 640, 360).expect("renders");
        assert!(two.block_height > one.block_height);
        let mut plated = style("One");
        plated.background = "#000000cc".to_owned();
        let plated = render(&fonts, &plated, 640, 360).expect("renders");
        assert!(plated.block_width > one.block_width);
        assert!(plated.block_height > one.block_height);
    }

    /// The star, heart, hexagon and diamond are solid at their middle and
    /// keep inside the box they report, the paint reaching near its edges.
    #[test]
    fn the_rounder_figures_fill_their_boxes() {
        for figure in [
            Figure::Star,
            Figure::Heart,
            Figure::Hexagon,
            Figure::Diamond,
        ] {
            let style = ShapeStyle {
                figure,
                size: 0.5,
                fill: "#ffffff".to_owned(),
                stroke: String::new(),
                stroke_width: 0.0,
            };
            let frame = render_shape_frame(&style, 400, 200).expect("paints");
            let alpha = |x: u32, y: u32| frame.rgba[((y * 400 + x) * 4 + 3) as usize];
            assert_eq!(alpha(200, 100), 255, "{figure:?} is solid at its middle");
            let (mut left, mut right, mut top, mut bottom) = (u32::MAX, 0, u32::MAX, 0);
            for y in 0..200 {
                for x in 0..400 {
                    if alpha(x, y) > 128 {
                        left = left.min(x);
                        right = right.max(x);
                        top = top.min(y);
                        bottom = bottom.max(y);
                    }
                }
            }
            let (w, h) = (right - left + 1, bottom - top + 1);
            assert!(
                w <= frame.block_width + 2 && w + 6 >= frame.block_width,
                "{figure:?} {w} vs {}",
                frame.block_width
            );
            assert!(
                h <= frame.block_height + 2 && h + 8 >= frame.block_height,
                "{figure:?} {h} vs {}",
                frame.block_height
            );
        }
    }

    /// A shape is painted centred, at the size the style says, and a rule
    /// is all stroke in the fill's colour when no outline colour is given.
    #[test]
    fn a_shape_is_painted_centred_at_its_size() {
        let square = ShapeStyle {
            figure: Figure::Square,
            size: 0.5,
            fill: "#ff0000".to_owned(),
            stroke: String::new(),
            stroke_width: 0.0,
        };
        let frame = render_shape_frame(&square, 400, 200).expect("paints");
        assert_eq!((frame.block_width, frame.block_height), (100, 100));
        let px = |x: u32, y: u32| {
            let at = ((y * 400 + x) * 4) as usize;
            (frame.rgba[at], frame.rgba[at + 3])
        };
        assert_eq!(px(200, 100), (255, 255), "the centre is red and solid");
        assert_eq!(px(140, 100).1, 0, "ten pixels past the edge is clear");
        assert_eq!(px(10, 10).1, 0, "and so is the corner");

        let line = ShapeStyle {
            figure: Figure::Line,
            size: 0.5,
            fill: "#00ff00".to_owned(),
            stroke: String::new(),
            stroke_width: 0.05,
        };
        let frame = render_shape_frame(&line, 400, 200).expect("paints");
        assert_eq!((frame.block_width, frame.block_height), (100, 10));
        let at = ((100 * 400 + 200) * 4) as usize;
        assert_eq!(
            (frame.rgba[at + 1], frame.rgba[at + 3]),
            (255, 255),
            "the rule runs through the centre in the fill's green"
        );
        let at = ((100 * 400 + 140) * 4) as usize;
        assert_eq!(frame.rgba[at + 3], 0, "and stops at its length");

        let png = render_shape(&square, 64, 64).expect("encodes");
        assert!(png.png.starts_with(b"\x89PNG"));
    }

    // ── colour emoji: https://github.com/jub0t/Concat/issues/276 ──

    /// The solid pixels whose colour passes: the words are white and
    /// their shadow and outline grey, so anything that passes is a
    /// picture's own.
    fn coloured_pixels(png: &[u8], passes: impl Fn(u8, u8, u8) -> bool) -> usize {
        let pixmap = Pixmap::decode_png(png).expect("our own PNG decodes");
        pixmap
            .pixels()
            .iter()
            .filter(|p| p.alpha() > 200 && passes(p.red(), p.green(), p.blue()))
            .count()
    }

    fn is_red(r: u8, g: u8, b: u8) -> bool {
        r > 150 && g < 90 && b < 90
    }

    fn is_blue(r: u8, g: u8, b: u8) -> bool {
        b > 150 && r < 90 && g < 90
    }

    /// The font's bytes with `extra` tables in the directory: laid out
    /// four bytes at a time as a sfnt likes, the directory in tag order,
    /// checksums summed. Enough for a test to give a real face tables it
    /// does not carry.
    fn with_tables(base: &[u8], extra: &[(&[u8], &[u8])]) -> Vec<u8> {
        let tables = usize::from(u16::from_be_bytes([base[4], base[5]]));
        let mut entries: Vec<(Vec<u8>, &[u8])> = Vec::with_capacity(tables + extra.len());
        for index in 0..tables {
            let at = 12 + index * 16;
            let word = |at: usize| {
                u32::from_be_bytes(base[at..at + 4].try_into().expect("four bytes")) as usize
            };
            let (offset, length) = (word(at + 8), word(at + 12));
            entries.push((base[at..at + 4].to_vec(), &base[offset..offset + length]));
        }
        entries.extend(extra.iter().map(|(tag, data)| (tag.to_vec(), *data)));
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        let count = entries.len() as u16;
        let entry_selector = (u16::BITS - 1 - count.leading_zeros()) as u16;
        let search_range = 16u16 << entry_selector;
        let mut out = Vec::new();
        out.extend_from_slice(&base[..4]); // the sfnt version
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&search_range.to_be_bytes());
        out.extend_from_slice(&entry_selector.to_be_bytes());
        out.extend_from_slice(&(count * 16 - search_range).to_be_bytes());

        // Each table padded to four bytes, as a sfnt likes.
        let padded: Vec<usize> = entries.iter().map(|(_, d)| (d.len() + 3) & !3).collect();
        let mut offsets = Vec::with_capacity(entries.len());
        let mut next = 12 + entries.len() * 16;
        for len in &padded {
            offsets.push(next);
            next += len;
        }
        for ((tag, data), offset) in entries.iter().zip(&offsets) {
            let mut sum = 0u32;
            for word in data.chunks(4) {
                let mut bytes = [0u8; 4];
                bytes[..word.len()].copy_from_slice(word);
                sum = sum.wrapping_add(u32::from_be_bytes(bytes));
            }
            out.extend_from_slice(tag);
            out.extend_from_slice(&sum.to_be_bytes());
            out.extend_from_slice(&(*offset as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        }
        for ((_, data), len) in entries.iter().zip(&padded) {
            out.extend_from_slice(data);
            out.resize(out.len() + (len - data.len()), 0);
        }
        out
    }

    /// The bundled face with `COLR` and `CPAL` laid over it: the glyph
    /// for `A` painted as two layered outlines - `L` in the palette's
    /// red, `I` in its blue. A colour face in the bytes a colour face
    /// ships, cut from a font the test already carries, so it runs on a
    /// machine with no fonts installed at all.
    fn layered_face() -> Vec<u8> {
        let face = ttf_parser::Face::parse(BUNDLED[0], 0).expect("the bundled face parses");
        let base = face.glyph_index('A').expect("an A").0;
        let first = face.glyph_index('L').expect("an L").0;
        let second = face.glyph_index('I').expect("an I").0;

        // COLR v0: a 14-byte header, one base glyph, two layers.
        let mut colr = Vec::new();
        colr.extend_from_slice(&0u16.to_be_bytes()); // version
        colr.extend_from_slice(&1u16.to_be_bytes()); // numBaseGlyphRecords
        colr.extend_from_slice(&14u32.to_be_bytes()); // baseGlyphRecordsOffset
        colr.extend_from_slice(&20u32.to_be_bytes()); // layerRecordsOffset
        colr.extend_from_slice(&2u16.to_be_bytes()); // numLayerRecords
        colr.extend_from_slice(&base.to_be_bytes());
        colr.extend_from_slice(&0u16.to_be_bytes()); // firstLayerIndex
        colr.extend_from_slice(&2u16.to_be_bytes()); // numLayers
        colr.extend_from_slice(&first.to_be_bytes());
        colr.extend_from_slice(&0u16.to_be_bytes()); // palette entry: red
        colr.extend_from_slice(&second.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes()); // palette entry: blue

        // CPAL v0: one palette of two entries, records at byte 14 - just
        // after the header's 12 bytes and the one palette index.
        let mut cpal = Vec::new();
        cpal.extend_from_slice(&0u16.to_be_bytes()); // version
        cpal.extend_from_slice(&2u16.to_be_bytes()); // numPaletteEntries
        cpal.extend_from_slice(&1u16.to_be_bytes()); // numPalettes
        cpal.extend_from_slice(&2u16.to_be_bytes()); // numColorRecords
        cpal.extend_from_slice(&14u32.to_be_bytes()); // colorRecordsArrayOffset
        cpal.extend_from_slice(&0u16.to_be_bytes()); // colorRecordIndices[0]
        cpal.extend_from_slice(&[0, 0, 255, 255]); // red: blue, green, red, alpha
        cpal.extend_from_slice(&[255, 0, 0, 255]); // blue

        with_tables(BUNDLED[0], &[(&b"COLR"[..], &colr), (&b"CPAL"[..], &cpal)])
    }

    /// A font set with no system fonts at all: the layered face and the
    /// bundled weights around it, no more.
    fn layered_fonts() -> Fonts {
        let mut db = fontdb::Database::new();
        db.load_font_data(layered_face());
        for face in &BUNDLED[1..] {
            db.load_font_data(face.to_vec());
        }
        // None of the weights around it is a regular, so a regular in
        // the database is the layered face - if it parsed at all.
        assert!(
            db.faces()
                .any(|info| { info.weight.0 == 400 && info.style == fontdb::Style::Normal }),
            "the layered face parses"
        );
        Fonts {
            db,
            cache: Mutex::default(),
        }
    }

    /// A face that paints a glyph in colours of its own draws it, and
    /// those colours are what lands: layered `COLR` paints over the
    /// words, in their palette's red and blue rather than the fill's
    /// white - which is all the same face without those tables can
    /// paint. And a colour face is the one borrowed first, whatever
    /// weight the title asked for.
    #[test]
    fn a_colr_face_paints_its_layers_in_their_own_colours() {
        let fonts = layered_fonts();
        let mut title = style("A");
        title.font_family = BUNDLED_FAMILY.to_owned();
        title.font_weight = 400.0;
        title.shadow = false;
        // Big enough that each layer's pixels are counted past doubt.
        title.font_size = 0.2;
        let layered = render(&fonts, &title, 640, 360).expect("renders");
        assert!(
            coloured_pixels(&layered.png, is_red) > 20,
            "the first layer's red"
        );
        assert!(
            coloured_pixels(&layered.png, is_blue) > 20,
            "the second layer's blue"
        );

        // The same face without those two tables paints only what the
        // words' fill says: no red and no blue anywhere.
        let mut plain_db = fontdb::Database::new();
        plain_db.load_font_data(BUNDLED[0].to_vec());
        let plain_fonts = Fonts {
            db: plain_db,
            cache: Mutex::default(),
        };
        let plain = render(&plain_fonts, &title, 640, 360).expect("renders");
        assert_eq!(coloured_pixels(&plain.png, is_red), 0);
        assert_eq!(coloured_pixels(&plain.png, is_blue), 0);

        // And the faces say so: `draws` calls the layered one colour
        // and the plain one an outline, and nearest takes the colour
        // face before weight ever comes into it.
        let bytes = layered_face();
        let cut = ttf_parser::Face::parse(&bytes, 0).expect("parses");
        assert_eq!(draws(&cut, 'A'), Some(Draw::Colour));
        let bundled = ttf_parser::Face::parse(BUNDLED[0], 0).expect("parses");
        assert_eq!(draws(&bundled, 'A'), Some(Draw::Outline));
        assert_eq!(draws(&bundled, '漢'), None, "no glyph, no drawing");

        let want = Want {
            weight: 700,
            italic: false,
        };
        let id = |weight: u16, slant: fontdb::Style| {
            fonts
                .db
                .faces()
                .find(|info| info.weight.0 == weight && info.style == slant)
                .expect("the face")
                .id
        };
        let bold = id(700, fontdb::Style::Normal);
        let colour_face = id(400, fontdb::Style::Normal);
        let mut covers = Covers::default();
        covers.plain.push(bold);
        covers.colour.push(colour_face);
        assert_eq!(
            fonts.nearest(Some(&covers), want),
            Some(colour_face),
            "colour before weight"
        );
        covers.colour.clear();
        assert_eq!(
            fonts.nearest(Some(&covers), want),
            Some(bold),
            "weight among the plain"
        );
        assert_eq!(fonts.nearest(None, want), None);
    }

    /// An emoji the style's face lacks is lent to a face that draws it
    /// in colour, and painted in those colours rather than the words'
    /// own. Skipped on a machine with no colour emoji face.
    #[test]
    fn an_emoji_is_painted_in_the_colours_of_the_face_that_draws_it() {
        let fonts = Fonts::new();
        let mut party = style("party 🎉 ❤️");
        party.font_family = BUNDLED_FAMILY.to_owned();
        party.shadow = false;
        let casting = fonts.cast(&party).expect("casts");
        let at = party.content.find('🎉').expect("the emoji");
        let lent = casting
            .faces
            .get(casting.paragraphs[0][at])
            .and_then(|(data, index)| ttf_parser::Face::parse((**data).as_ref(), *index).ok())
            .is_some_and(|face| draws(&face, '🎉') == Some(Draw::Colour));
        if !lent {
            eprintln!("no colour face on this machine draws 🎉; skipped");
            return;
        }
        let out = render(&fonts, &party, 640, 360).expect("renders");
        let picture = coloured_pixels(&out.png, |r, g, b| {
            r.max(g).max(b).saturating_sub(r.min(g).min(b)) > 60
        });
        assert!(
            picture > 50,
            "{picture} coloured pixels: the emoji came out in colour"
        );
    }
