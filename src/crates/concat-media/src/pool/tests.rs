// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::*;
    use crate::encode::{EncodeOptions, Encoder, FrameSink};


    #[test]
    fn oversized_replacement_removes_the_old_value_without_evicting_unrelated_frames() {
        let mut cache = FrameCache::new(8);
        let frame = || Arc::new(Frame::black(1, 1));
        let oversized = Arc::new(Frame::black(2, 2));

        cache.insert(1, frame());
        cache.insert(2, frame());
        assert_eq!(cache.held(), 8);
        assert_eq!(cache.len(), 2);

        assert_eq!(cache.insert(1, oversized), 0);
        assert!(cache.get(&1).is_none(), "the obsolete frame must not survive replacement");
        assert!(cache.get(&2).is_some(), "an unrelated cached frame must remain");
        assert_eq!(cache.held(), 4);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn oversized_frame_is_not_cached_with_a_zero_budget() {
        let mut cache = FrameCache::new(0);
        assert_eq!(cache.insert(1, Arc::new(Frame::black(1, 1))), 0);
        assert!(cache.is_empty());
        assert_eq!(cache.held(), 0);
    }

    #[test]
    fn frame_cache_reports_budget_and_lru_evictions() {
        let mut cache = FrameCache::new(8);
        let frame = || Arc::new(Frame::black(1, 1));

        cache.insert(1, frame());
        cache.insert(2, frame());
        assert_eq!(cache.held(), 8);
        assert_eq!(cache.budget(), 8);

        // Touch key 1 so key 2 becomes the least-recently-used frame.
        assert!(cache.get(&1).is_some());
        assert_eq!(cache.insert(3, frame()), 1);
        assert!(cache.get(&2).is_none());
        assert!(cache.get(&1).is_some());
        assert!(cache.get(&3).is_some());
        assert_eq!(cache.held(), 8);
    }

    #[test]
    fn the_access_policy_rolls_forward_and_seeks_backward() {
        assert_eq!(
            plan_access(Some(10), 10),
            Access::Roll(0),
            "the very next frame"
        );
        assert_eq!(
            plan_access(Some(10), 30),
            Access::Roll(20),
            "a short hop ahead"
        );
        assert_eq!(plan_access(Some(10), 9), Access::Seek, "behind means seek");
        assert_eq!(
            plan_access(Some(10), 10 + ROLL_FORWARD_FRAMES + 1),
            Access::Seek,
            "too far ahead means seek"
        );
        assert_eq!(
            plan_access(None, 5),
            Access::Seek,
            "unknown position means seek"
        );
    }

    /// A reader is claimed for a frame just ahead of it, or one the
    /// prefetch race has already carried it a few frames past; anything
    /// further behind is a seek, which another reader may serve better.
    #[test]
    fn a_reader_serves_a_frame_just_behind_it_as_well_as_one_ahead() {
        assert_eq!(claim_cost(10, 12), Some(2), "just ahead rolls");
        assert_eq!(
            claim_cost(10, 9),
            Some(1),
            "one behind: its neighbour won the race"
        );
        let ahead = i64::from(crate::prefetch::AHEAD);
        assert_eq!(claim_cost(10 + ahead, 10), Some(ahead));
        assert_eq!(claim_cost(11 + ahead, 10), None, "further behind seeks");
        assert_eq!(claim_cost(10, 10 + ROLL_FORWARD_FRAMES + 1), None);
    }

    /// Playing through a variable-rate recording's still stretch shows the
    /// picture held there at every instant of it, and only then the next
    /// movement - read once, not decoded again for every frame of the
    /// pause. The fixture is white to 0.3 s at 30 fps, with no frame until
    /// black starts at 2 s; its average rate is under 8, and indexed by it
    /// the white frames shared slots and the black came half a pause early
    /// (#457).
    #[test]
    fn playback_through_a_still_screen_holds_the_picture_until_it_moves() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/vfr-still-screen.mp4");
        let pool = ReaderPool::new(64 << 20, 4);
        let mut decoded_in_pause = 0;
        for index in 0..69 {
            let time = Rational::new(index, 30);
            let before = pool.stats();
            let frame = pool
                .frame(&FrameRequest::new(path, time, 32, 32))
                .unwrap_or_else(|error| panic!("{}: {error}", time.as_f64()));
            if (10..59).contains(&index) {
                decoded_in_pause += pool.stats().since(before).decoded;
            }
            let white = frame.pixels()[0] > 200;
            assert_eq!(white, index < 60, "at {:.3} s", time.as_f64());
        }
        assert!(
            decoded_in_pause <= 1,
            "{decoded_in_pause} frames decoded while the screen held still"
        );
    }

    /// The level is the source halved while it still covers the request,
    /// never smaller than the request and never larger than the source.
    #[test]
    fn a_level_is_the_source_halved_while_it_still_covers() {
        assert_eq!(level_for((1920, 1080), (960, 540)), (960, 540));
        assert_eq!(level_for((3840, 2160), (960, 540)), (960, 540));
        assert_eq!(level_for((1920, 1080), (1280, 720)), (1920, 1080));
        assert_eq!(level_for((1920, 1080), (1000, 500)), (1920, 1080));
        assert_eq!(
            level_for((640, 360), (1280, 720)),
            (640, 360),
            "never upscaled"
        );
        assert_eq!(level_for((1080, 1920), (270, 480)), (270, 480));
        assert_eq!(level_for((7, 5), (2, 2)), (2, 2), "even, and at least two");
    }

    /// The playing half-scale cover of a 720x960 portrait clip drawn into
    /// 396x528 is a tenth short of the output: the 360x480 half still covers
    /// it, so playback decodes a quarter of the pixels. A paused cover is
    /// exact, and the same clip there stays at full size. This is the step
    /// that used to cost a keyframe catch-up decode on every scale change.
    #[test]
    fn a_moving_cover_a_tenth_short_takes_the_half_level() {
        assert_eq!(level_for((720, 960), (356, 475)), (360, 480));
        assert_eq!(level_for((720, 960), (396, 528)), (720, 960));
    }

    #[test]
    fn the_cache_evicts_least_recently_used_within_budget() {
        // Frames are 16 bytes each (2x2); budget holds exactly two.
        let mut cache = FrameCache::new(32);
        let key = |index: i64| SourceKey {
            path: PathBuf::from("a.mp4"),
            width: 2,
            height: 2,
            index,
            range: None,
            deep: false,
        };
        cache.insert(key(0), Arc::new(Frame::black(2, 2)));
        cache.insert(key(1), Arc::new(Frame::black(2, 2)));
        assert_eq!(cache.len(), 2);

        // Touch 0 so 1 is the coldest, then overflow.
        assert!(cache.get(&key(0)).is_some());
        cache.insert(key(2), Arc::new(Frame::black(2, 2)));

        assert_eq!(cache.len(), 2);
        assert!(cache.get(&key(0)).is_some(), "recently touched survives");
        assert!(cache.get(&key(1)).is_none(), "coldest was evicted");
        assert!(cache.get(&key(2)).is_some());
        assert_eq!(cache.held(), 32);
    }

    /// A still held in memory is served under its name at the size asked
    /// for, and a newer still under the same name replaces it, frames cut
    /// from the old one included.
    #[test]
    fn a_held_still_is_served_at_any_size_and_replaced_whole() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let path = Path::new("memory://titles/test");
        let mut first = Frame::black(64, 32);
        first.fill([255, 0, 0, 255]);
        pool.hold_still(path, Arc::new(first));
        let same = pool
            .frame_at(path, Rational::ZERO, 64, 32, true, None, None, None, false)
            .expect("its own size");
        assert_eq!((same.width(), same.height()), (64, 32));
        assert_eq!(&same.pixels()[..4], &[255, 0, 0, 255]);
        let half = pool
            .frame(&FrameRequest::new(path, Rational::ZERO, 32, 16).as_still(true))
            .expect("half size");
        assert_eq!((half.width(), half.height()), (32, 16));
        assert_eq!(half.pixels()[0], 255, "still red when scaled");
        let mut second = Frame::black(64, 32);
        second.fill([0, 0, 255, 255]);
        pool.hold_still(path, Arc::new(second));
        let again = pool
            .frame(&FrameRequest::new(path, Rational::ZERO, 32, 16).as_still(true))
            .expect("half size again");
        assert_eq!(
            again.pixels()[2],
            255,
            "the old cut is gone with the old still"
        );
    }

    /// A memory trim releases pixel buffers but must not discard project
    /// mappings needed to keep proxy playback and scrub-copy selection stable.
    #[test]
    fn trim_memory_releases_stills_and_preserves_project_media_mappings() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let still_path = PathBuf::from("memory://titles/trimmed");
        let original = PathBuf::from("media/original.mp4");
        let proxy = PathBuf::from("cache/proxy.mp4");
        let scrub = PathBuf::from("cache/scrub.mp4");
        let frame = Arc::new(Frame::black(32, 32));
        let weak = Arc::downgrade(&frame);

        pool.hold_still(&still_path, Arc::clone(&frame));
        pool.adopt_proxy(&original, proxy.clone());
        pool.adopt_scrub(&original, scrub.clone());
        drop(frame);

        let before = pool.cache_memory();
        assert!(before.still_bytes > 0);
        pool.trim_memory();

        let after = pool.cache_memory();
        assert_eq!(after.still_bytes, 0);
        assert_eq!(after.source_bytes, 0);
        assert_eq!(after.treated_bytes, 0);
        assert_eq!(after.source_budget, before.source_budget);
        assert_eq!(after.treated_budget, before.treated_budget);
        assert!(weak.upgrade().is_none(), "trim releases held still pixels");
        assert_eq!(pool.proxy_of(&original), Some(proxy));
        assert_eq!(pool.scrub_of(&original), Some(scrub));
        assert!(
            pool.facts.lock().expect("facts lock").contains_key(&still_path),
            "small probed metadata survives the pixel-buffer trim"
        );
    }

    /// Closing a project must release title/still frames that are not in either LRU.
    #[test]
    fn clear_releases_stills_held_only_in_memory() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let path = Path::new("memory://titles/cleared");
        let frame = Arc::new(Frame::black(16, 16));
        let weak = Arc::downgrade(&frame);
        pool.hold_still(path, Arc::clone(&frame));
        drop(frame);

        assert!(weak.upgrade().is_some(), "the pool owns the held still");
        pool.clear();
        assert!(
            weak.upgrade().is_none(),
            "clearing the pool releases held still pixels"
        );
    }

    #[test]
    fn held_stills_evict_oldest_to_stay_within_byte_budget() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let still_bytes = 1024 * 512 * 4;
        for index in 0..5 {
            let path = PathBuf::from(format!("memory://titles/budget-{index}"));
            pool.hold_still(&path, Arc::new(Frame::black(1024, 512)));
        }

        let memory = pool.cache_memory();
        assert_eq!(memory.still_budget, 8 * 1024 * 1024);
        assert_eq!(memory.still_bytes, memory.still_budget);
        assert_eq!(memory.managed_bytes(), memory.cached_bytes() + memory.still_bytes);

        let held = pool.memory.lock().expect("still lock");
        assert!(!held.frames.contains_key(Path::new("memory://titles/budget-0")));
        assert!(held.frames.contains_key(Path::new("memory://titles/budget-4")));
        assert_eq!(held.frames.len(), 4);
        assert_eq!(held.bytes, still_bytes * 4);
    }

    #[test]
    fn a_single_oversized_still_is_kept_alone_and_reported() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let small = PathBuf::from("memory://titles/small");
        let large = PathBuf::from("memory://titles/large");
        pool.hold_still(&small, Arc::new(Frame::black(64, 64)));
        pool.hold_still(&large, Arc::new(Frame::black(4096, 1024)));

        let memory = pool.cache_memory();
        assert_eq!(memory.still_bytes, 4096 * 1024 * 4);
        assert!(memory.still_bytes > memory.still_budget);
        let held = pool.memory.lock().expect("still lock");
        assert_eq!(held.frames.len(), 1);
        assert!(!held.frames.contains_key(&small));
        assert!(held.frames.contains_key(&large));
    }

    #[test]
    fn replacing_a_held_still_updates_its_byte_accounting() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let path = PathBuf::from("memory://titles/replaced");
        pool.hold_still(&path, Arc::new(Frame::black(1024, 512)));
        assert_eq!(pool.cache_memory().still_bytes, 1024 * 512 * 4);

        pool.hold_still(&path, Arc::new(Frame::black(256, 128)));
        assert_eq!(pool.cache_memory().still_bytes, 256 * 128 * 4);
        let held = pool.memory.lock().expect("still lock");
        assert_eq!(held.frames.len(), 1);
        assert_eq!(held.order.len(), 1);
    }

    #[test]
    fn replacing_a_still_refreshes_its_eviction_recency() {
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let first = PathBuf::from("memory://titles/first");
        let second = PathBuf::from("memory://titles/second");
        let newest = PathBuf::from("memory://titles/newest");
        pool.hold_still(&first, Arc::new(Frame::black(1024, 512)));
        pool.hold_still(&second, Arc::new(Frame::black(1024, 512)));
        pool.hold_still(&first, Arc::new(Frame::black(512, 512)));
        pool.hold_still(&newest, Arc::new(Frame::black(1536, 1024)));

        let held = pool.memory.lock().expect("still lock");
        assert!(!held.frames.contains_key(&second), "least-recent still evicted");
        assert!(held.frames.contains_key(&first), "refreshed still survives");
        assert!(held.frames.contains_key(&newest));
        assert_eq!(held.bytes, 7 * 1024 * 1024);
    }

    #[test]
    fn an_oversized_frame_is_served_but_never_cached() {
        let mut cache = FrameCache::new(8);
        cache.insert(
            SourceKey {
                path: PathBuf::from("a"),
                width: 2,
                height: 2,
                index: 0,
                range: None,
                deep: false,
            },
            Arc::new(Frame::black(2, 2)),
        );
        assert!(cache.is_empty(), "16 bytes cannot fit an 8 byte budget");
    }

    /// A short video whose frames are identifiable by colour: the red
    /// channel encodes the frame index (x2 to survive compression
    /// rounding).
    pub(crate) fn counting_video(name: &str, size: u32, frames: u32) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("concat-pool-{name}-{}.mp4", std::process::id()));
        let mut encoder = Encoder::create(
            &path,
            size,
            size,
            FrameRate::THIRTY,
            &EncodeOptions::default(),
        )
        .expect("the linked FFmpeg encodes h264");
        for index in 0..frames {
            let mut frame = Frame::black(size, size);
            frame.fill([(index * 2).min(255) as u8, 40, 40, 255]);
            encoder.write_frame(&frame).expect("writes");
        }
        encoder.finish().expect("finishes");
        path
    }

    /// End to end against the linked FFmpeg: encode a tiny video whose frames
    /// are identifiable by colour, then read arbitrary frames back out of
    /// order.
    #[test]
    fn random_access_returns_the_right_frames() {
        let path = counting_video("random", 64, 90);

        let pool = ReaderPool::new(64 * 1024 * 1024, 4);
        let rate = FrameRate::THIRTY;
        let red_at = |pool: &ReaderPool, index: i64| -> i64 {
            let frame = pool
                .frame_at(
                    &path,
                    rate.time_of_frame(index),
                    64,
                    64,
                    false,
                    None,
                    None,
                    None,
                    false,
                )
                .expect("frame decodes");
            i64::from(frame.pixel(32, 32).expect("in bounds")[0])
        };

        // Forward, backward, far jump, and revisit - the scrub shapes.
        let near = |got: i64, index: i64| (got - index * 2).abs() <= 8;
        let at_10 = red_at(&pool, 10);
        assert!(near(at_10, 10), "frame 10 read {at_10}");
        let at_50 = red_at(&pool, 50);
        assert!(near(at_50, 50), "frame 50 read {at_50}");
        let back_at_20 = red_at(&pool, 20);
        assert!(near(back_at_20, 20), "backward to 20 read {back_at_20}");
        let again_at_50 = red_at(&pool, 50);
        assert_eq!(
            again_at_50, at_50,
            "revisit must come from cache, identical"
        );
        assert!(
            pool.cached_bytes() > 0,
            "rolling forward populated the cache"
        );

        // Far past the end - a clip that outlives its media. The last real
        // frame is the answer, not an error: a seek there decodes nothing,
        // and nothing must not become a zero-byte frame or a black monitor.
        let past_end = red_at(&pool, 300);
        assert!(
            near(past_end, 89),
            "past the end read {past_end}, wanted the last frame"
        );

        let _ = std::fs::remove_file(&path);
    }

    /// The default export pool obeys Android's application memory class when one is supplied.
    #[test]
    fn an_android_memory_class_limits_default_export_pools() {
        const MB: u64 = 1024 * 1024;
        assert_eq!(
            ReaderPool::frame_budget_for(None, Some(256 * MB)),
            (256 * MB / 3 / 9 * 8 + (256 * MB / 3 % 9) * 8 / 9) as usize
        );
        assert_eq!(
            ReaderPool::frame_budget_for(None, Some(512 * MB)),
            (512 * MB / 3 / 9 * 8 + (512 * MB / 3 % 9) * 8 / 9) as usize
        );
        assert_eq!(ReaderPool::frame_budget_for(None, None), 512 * MB as usize);
    }

    /// The frame cache and retained stills together stay within one third
    /// of the supplied Android application memory class, including low classes.
    #[test]
    fn android_frame_and_still_budgets_share_the_app_allowance() {
        const MB: u64 = 1024 * 1024;
        for class_mb in [16_u64, 24, 32, 64, 128, 256, 512, 1024] {
            let class_bytes = class_mb * MB;
            let frame = ReaderPool::frame_budget_for(None, Some(class_bytes));
            let still = super::still_frame_budget(frame as usize);
            let combined = frame as u64 + still as u64;
            assert!(
                combined <= class_bytes / 3,
                "{class_mb} MiB class: frame={frame}, still={still}, combined={combined}"
            );
            assert!(frame > 0, "{class_mb} MiB class must retain a usable cache");
        }
    }

    /// A low Android memory class must not be raised to the desktop's 32 MiB floor.
    #[test]
    fn low_android_still_budget_is_not_overridden_by_desktop_minimums() {
        const MB: u64 = 1024 * 1024;
        let frame = ReaderPool::frame_budget_for(None, Some(16 * MB));
        assert!(frame < 32 * MB as usize);
        assert!(frame > 0);
        assert!(super::still_frame_budget(frame) < 8 * MB as usize);
    }

    /// The frame cache is a sixteenth of physical memory, held between 256 MB and 1 GB,
    /// unless an application memory class supplies a lower Android-safe ceiling.
    #[test]
    fn the_frame_cache_is_sized_to_the_machine() {
        const MB: u64 = 1024 * 1024;
        const GB: u64 = 1024 * MB;
        let mb = |bytes: usize| bytes / (1024 * 1024);
        assert_eq!(mb(ReaderPool::frame_budget(Some(2 * GB))), 256);
        assert_eq!(mb(ReaderPool::frame_budget(Some(8 * GB))), 512);
        assert_eq!(mb(ReaderPool::frame_budget(Some(16 * GB))), 1024);
        assert_eq!(mb(ReaderPool::frame_budget(Some(128 * GB))), 1024);
        assert_eq!(mb(ReaderPool::frame_budget(None)), 512);
        assert_eq!(mb(ReaderPool::frame_budget_for(Some(8 * GB), Some(256 * MB))), 75);
        assert_eq!(mb(ReaderPool::frame_budget_for(Some(8 * GB), Some(512 * MB))), 151);
        assert_eq!(mb(ReaderPool::frame_budget_for(Some(8 * GB), Some(1024 * MB))), 303);
        assert_eq!(mb(ReaderPool::frame_budget_for(Some(8 * GB), Some(128 * MB))), 37);
    }

    /// A reader nobody has asked for in a while is closed; one asked for
    /// since is kept, and the next frame from a closed one opens it again.
    #[test]
    fn idle_readers_are_closed_and_reopened_on_demand() {
        let path = counting_video("idle-readers", 32, 10);
        let pool = ReaderPool::new(64 * 1024 * 1024, 4);
        let at =
            |frame: i64| FrameRequest::new(&path, FrameRate::THIRTY.time_of_frame(frame), 32, 32);
        pool.frame(&at(1)).expect("decodes");
        let warm = |pool: &ReaderPool| pool.readers.lock().expect("lock").warm.len();
        assert_eq!(warm(&pool), 1);
        assert_eq!(
            pool.close_idle(std::time::Duration::from_secs(60)),
            0,
            "fresh"
        );
        assert_eq!(warm(&pool), 1);
        assert_eq!(pool.close_idle(std::time::Duration::ZERO), 1, "idle");
        assert_eq!(warm(&pool), 0);
        pool.frame(&at(7)).expect("decodes again");
        assert_eq!(warm(&pool), 1);
        let _ = std::fs::remove_file(&path);
    }

    /// A transition between two cuts of one file reads two places in step.
    /// Each gets a reader of its own, and once both are warm every frame
    /// costs one decode - not a seek and a walk from the keyframe, back and
    /// forth, as one shared reader made it.
    #[test]
    fn two_places_in_one_file_read_in_step_each_keep_a_reader() {
        // Both places in the first half of the file; see
        // `a_scrub_over_covered_ground_never_decodes_again`.
        let path = counting_video("in-step", 64, 300);
        let pool = ReaderPool::new(64 * 1024 * 1024, 8);
        let rate = FrameRate::THIRTY;
        let read = |index: i64| {
            pool.frame_at(
                &path,
                rate.time_of_frame(index),
                64,
                64,
                false,
                None,
                None,
                None,
                false,
            )
            .expect("decodes");
        };
        let (out, into) = (10, 100);
        read(out);
        read(into);
        let warm = || pool.readers.lock().expect("lock").warm.len();
        assert_eq!(warm(), 2, "one reader for each side");
        let before = pool.stats();
        for step in 1..=20 {
            read(out + step);
            read(into + step);
        }
        assert_eq!(warm(), 2);
        assert_eq!(
            pool.stats().since(before).decoded,
            40,
            "one decode per frame, no seeks"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_untreated_frame_at_any_size_is_the_source_itself() {
        let path = counting_video("any-size", 64, 30);
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let time = FrameRate::THIRTY.time_of_frame(5);
        let before = pool.stats();
        let small = pool
            .frame(&FrameRequest::new(&path, time, 20, 20).at_any_size(true))
            .expect("decodes");
        let larger = pool
            .frame(&FrameRequest::new(&path, time, 30, 30).at_any_size(true))
            .expect("decodes");
        assert!(Arc::ptr_eq(&small, &larger), "one cached source frame");
        assert!(
            small.width() >= 30 && small.height() >= 30,
            "the level covers"
        );
        assert_eq!(pool.stats().since(before).treated, 0);

        let treated = pool
            .frame(
                &FrameRequest::new(&path, time, 20, 20)
                    .at_any_size(true)
                    .filtered(Some("negate")),
            )
            .expect("treats");
        assert_eq!((treated.width(), treated.height()), (20, 20));
        assert_eq!(pool.stats().since(before).treated, 1);
    }

    #[test]
    fn a_scrub_over_covered_ground_never_decodes_again() {
        // The first half of the file only: the mp4 muxer leaves the last
        // frame's duration unwritten, so the probed rate of a short
        // synthetic file runs a hair fast and the second half's indices
        // land one frame late. Real footage is thousands of frames, where
        // the hair is nothing; a benchmark wants exact counts.
        let frames: u32 = 50;
        let path = counting_video("scrub", 64, 120);
        let pool = ReaderPool::new(64 * 1024 * 1024, 4);
        let rate = FrameRate::THIRTY;
        // Forward and back again, at half size: what a monitor asks.
        let route: Vec<i64> = (0..i64::from(frames))
            .chain((0..i64::from(frames)).rev())
            .collect();

        let pass = |label: &str, pre: Option<&str>, chain: Option<&str>| -> (CacheStats, i64) {
            let before = pool.stats();
            let started = std::time::Instant::now();
            let mut sample = 0;
            for &index in &route {
                let request = FrameRequest::new(&path, rate.time_of_frame(index), 32, 32)
                    .prefiltered(pre)
                    .filtered(chain);
                let frame = pool.frame(&request).expect("frame decodes");
                assert_eq!((frame.width(), frame.height()), (32, 32));
                if index == 20 {
                    sample = i64::from(frame.pixel(16, 16).expect("in bounds")[0]);
                }
            }
            let stats = pool.stats().since(before);
            println!(
                "{label}: {} requests in {:?}; {stats:?}",
                route.len(),
                started.elapsed(),
            );
            (stats, sample)
        };

        let (first, plain) = pass("plain", None, None);
        assert!(
            first.decoded >= u64::from(frames),
            "the first pass decodes the footage: {first:?}"
        );
        assert!((plain - 40).abs() <= 8, "frame 20 read red {plain}");
        assert_eq!(
            first.source_hits,
            u64::from(frames),
            "the way back is source hits: {first:?}"
        );

        // An effect knob turned: every frame is a source hit and a filter,
        // and the pixels are the effect's.
        let (effected, negated) = pass("negate", None, Some("negate"));
        assert_eq!(
            effected.decoded, 0,
            "an effect must not decode: {effected:?}"
        );
        assert_eq!(effected.source_hits, u64::from(frames), "{effected:?}");
        assert_eq!(effected.treated, u64::from(frames), "{effected:?}");
        assert_eq!(
            effected.treated_hits,
            u64::from(frames),
            "the way back is treated hits: {effected:?}"
        );
        assert!(negated > 180, "negated red is high, read {negated}");

        // The crop changed: the same, through the crop.
        let (cropped, _) = pass(
            "crop",
            Some("crop=w=floor(iw*0.5/2)*2:h=floor(ih*0.5/2)*2:x=0:y=0"),
            Some("negate"),
        );
        assert_eq!(cropped.decoded, 0, "a crop must not decode: {cropped:?}");
        assert_eq!(cropped.source_hits, u64::from(frames), "{cropped:?}");

        // Back to plain: the level is the size asked for, so every request
        // is the source frame itself - and the very same frames.
        let (again, plain_again) = pass("plain again", None, None);
        assert_eq!(again.decoded, 0, "{again:?}");
        assert_eq!(again.treated, 0, "{again:?}");
        assert_eq!(again.source_hits, route.len() as u64, "{again:?}");
        assert_eq!(plain_again, plain);

        let _ = std::fs::remove_file(&path);
    }

    /// A container that claims one frame more than it holds: the request
    /// for that frame gets the last real one, and asking again costs a
    /// lookup, not another seek and walk from the keyframe.
    #[test]
    fn a_request_past_the_last_frame_is_remembered_under_its_index() {
        let path = counting_video("past-end", 32, 30);
        let pool = ReaderPool::new(64 * 1024 * 1024, 1);
        let rate = FrameRate::THIRTY;
        // Straight to the end and past it, twice over.
        let past = FrameRequest::new(&path, rate.time_of_frame(200), 32, 32);
        let first = pool.frame(&past).expect("the last frame stands in");
        let before = pool.stats();
        let again = pool.frame(&past).expect("still");
        assert!(Arc::ptr_eq(&first, &again), "the same remembered frame");
        assert_eq!(pool.stats().since(before).decoded, 0, "no second walk");
        let _ = std::fs::remove_file(&path);
    }

    /// A proxy that has gone from disk is forgotten on the first request
    /// that asks for it, and the original serves the frame.
    #[test]
    fn a_proxy_that_vanished_falls_back_to_the_original() {
        let path = counting_video("proxy-gone", 32, 10);
        let pool = ReaderPool::new(64 * 1024 * 1024, 2);
        let gone =
            std::env::temp_dir().join(format!("concat-no-such-proxy-{}.mp4", std::process::id()));
        pool.adopt_proxy(&path, gone.clone());
        assert_eq!(pool.proxy_of(&path), Some(gone));
        let frame = pool
            .frame(
                &FrameRequest::new(&path, FrameRate::THIRTY.time_of_frame(3), 32, 32)
                    .from_proxy(true),
            )
            .expect("the original serves the frame");
        assert_eq!((frame.width(), frame.height()), (32, 32));
        assert!(
            pool.proxy_of(&path).is_none(),
            "the dead proxy is forgotten"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// A request that says so reads the adopted proxy, under its own key;
    /// a request that does not reads the original.
    #[test]
    fn a_proxy_is_read_when_asked_for_and_the_original_otherwise() {
        let original = counting_video("proxied", 64, 30);
        let proxy = counting_video("proxy", 32, 30);
        let pool = ReaderPool::new(64 * 1024 * 1024, 4);
        pool.adopt_proxy(&original, proxy.clone());
        let rate = FrameRate::THIRTY;

        let request = FrameRequest::new(&original, rate.time_of_frame(10), 16, 16);
        let from_original = pool.source(&request).expect("original decodes");
        assert_eq!(
            (from_original.width(), from_original.height()),
            (16, 16),
            "64 halved twice covers 16"
        );
        let from_proxy = pool
            .source(&request.clone().from_proxy(true))
            .expect("proxy decodes");
        assert_eq!((from_proxy.width(), from_proxy.height()), (16, 16));
        let stats = pool.stats();
        assert!(stats.decoded >= 2, "both files were read: {stats:?}");
        assert_eq!(pool.proxy_of(&original), Some(proxy.clone()));

        pool.clear();
        assert_eq!(pool.proxy_of(&original), None, "cleared with the rest");
        let _ = std::fs::remove_file(&original);
        let _ = std::fs::remove_file(&proxy);
    }

    /// A JPEG still through a pool that cannot cache: every request has to
    /// decode afresh from the same warm reader. FFmpeg's image demuxer
    /// reads a single JPEG once and never again after a seek, so this
    /// fails the moment a still is sought - which is every request, unless
    /// stills are read repeating and never sought.
    #[test]
    fn a_jpeg_still_is_served_again_and_again_without_a_seek() {
        let path = std::env::temp_dir().join("concat-pool-still.jpg");
        let mut frame = Frame::black(64, 64);
        frame.fill([200, 30, 30, 255]);
        let bytes = crate::encode::jpeg(&frame, 2).expect("the linked FFmpeg encodes jpeg");
        std::fs::write(&path, bytes).expect("writes the still");

        let pool = ReaderPool::new(1, 4);
        for attempt in 0..3 {
            let got = pool
                .frame(
                    &FrameRequest::new(&path, FrameRate::THIRTY.time_of_frame(attempt), 64, 64)
                        .as_still(true),
                )
                .unwrap_or_else(|error| panic!("request {attempt} decodes: {error}"));
            let red = got.pixel(32, 32).expect("in bounds")[0];
            assert!(
                red > 150,
                "request {attempt} read red {red}, wanted the still"
            );
        }

        let _ = std::fs::remove_file(&path);
    }
