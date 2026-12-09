// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::{COAST, Shared, sweep_plan, wav_data_range};
    use std::sync::atomic::Ordering;

    #[test]
    /// The speakers say a buffer a fifth of a second after it is mixed:
    /// Play at 5 s holds the clock at 5 s until its sound is heard, and
    /// from then the clock is what is heard, not what was mixed.
    #[test]
    fn the_clock_is_what_the_speakers_say() {
        let shared = Shared::new();
        shared.playing.store(true, Ordering::Relaxed);
        shared.stamp(5.0);
        // The first buffer, mixed from 5 s, is heard in 0.2 s.
        shared.stamp_heard(4.8, 5.0);
        assert_eq!(shared.position(), 5.0, "held where Play put it");
        assert_eq!(shared.position_now(), 5.0, "and not run on yet");
        // A second on, the mix is at 6.2 s and the speakers at 6 s.
        shared.stamp_heard(6.0, 5.0);
        assert_eq!(shared.position(), 6.0);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = shared.position_now();
        assert!(now > 6.015 && now < 6.0 + COAST.as_secs_f64(), "{now}");
    }

    #[test]
    /// A start hold is measured from Play to the first stamp the sound gets
    /// past the floor, reporting the largest latency the device claimed while
    /// it lasted; stamps still under the floor keep the watch alive, and one
    /// measurement is all a play gets.
    fn a_start_hold_is_measured_until_the_sound_passes_the_floor() {
        let shared = Shared::new();
        shared
            .play_pending_since_micros
            .store(shared.now_micros() - 480_000, Ordering::Relaxed);
        shared.hold_max_ahead_micros.store(120_000, Ordering::Relaxed);

        // The sound is still behind the floor: the hold continues, and the
        // device's larger claim along the way is what is kept.
        assert_eq!(
            shared.note_start_stamp(0.0, 0.0, std::time::Duration::from_millis(200)),
            None
        );
        assert_ne!(shared.play_pending_since_micros.load(Ordering::Relaxed), 0);

        // A buffer heard past the floor ends the hold: half a second from
        // Play, with the largest claimed latency along the way.
        let (held, claimed) = shared
            .note_start_stamp(0.1, 0.0, std::time::Duration::from_millis(150))
            .expect("the hold ends when the sound gets past the floor");
        assert!((0.48..=0.53).contains(&held), "held = {held}");
        assert!((claimed - 0.2).abs() < 1e-9, "claimed = {claimed}");

        // The watch is spent: a later stamp measures nothing.
        assert_eq!(
            shared.note_start_stamp(0.5, 0.0, std::time::Duration::from_millis(50)),
            None
        );
    }

    #[test]
    fn the_clock_runs_on_between_buffers_but_not_past_a_stall() {
        let shared = Shared::new();
        shared.stamp(5.0);
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(shared.position_now(), 5.0, "a paused clock holds");

        shared.playing.store(true, Ordering::Relaxed);
        shared.stamp(5.0);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = shared.position_now();
        assert!(now > 5.015 && now < 5.0 + COAST.as_secs_f64(), "{now}");
        assert_eq!(shared.position(), 5.0, "the device's own word is unchanged");

        std::thread::sleep(COAST + std::time::Duration::from_millis(20));
        let stalled = shared.position_now();
        assert!(
            (stalled - (5.0 + COAST.as_secs_f64())).abs() < 1e-3,
            "{stalled}"
        );

        // A reader between a callback's two stores - the new position, the
        // old origin - reads no earlier than the device's word, not back.
        shared.stamp(5.0);
        shared.position_micros.store(5_010_000, Ordering::Relaxed);
        let between = shared.position_now();
        assert!(
            (5.01..=5.01 + COAST.as_secs_f64()).contains(&between),
            "{between}"
        );
    }

    /// A minimal RIFF/WAVE: fmt chunk, then a data chunk with `samples`.
    fn wav(data_size: u32, samples: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // pipe placeholder
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.extend_from_slice(samples);
        bytes
    }

    fn layer(start: f64, duration: f64) -> concat_media::audio::AudioBus {
        concat_media::audio::AudioBus {
            start,
            duration,
            filter_chain: "lowpass=f=60,lowpass=f=60".to_owned(),
            strength: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        }
    }

    fn tone_spec(path: &std::path::Path, start: f64, duration: f64) -> super::ClipSpec {
        super::ClipSpec {
            path: path.to_string_lossy().into_owned(),
            audio_stream: None,
            start,
            duration,
            source_start: 0.0,
            volume: 1.0,
            volume_curve: Vec::new(),
            fade_in: 0.0,
            fade_out: 0.0,
            speed: 1.0,
            preserve_pitch: true,
            chain: String::new(),
            bus: None,
        }
    }

    /// Layers that touch or overlap are mixed as one stretch, apart from
    /// one further on; each stretch takes the clips with something inside
    /// it, and the clips stay in the set.
    #[test]
    fn sound_layers_are_mixed_in_stretches_of_the_clips_beneath_them() {
        let path = std::path::Path::new("a.wav");
        let specs = vec![tone_spec(path, 0.0, 2.0), tone_spec(path, 5.0, 3.0)];
        let mixed =
            super::with_sound_layers(specs, &[layer(1.0, 1.0), layer(6.0, 1.0), layer(1.5, 1.0)]);
        assert_eq!(mixed.len(), 4, "two clips and two stretches");
        let stretches: Vec<&super::ClipSpec> =
            mixed.iter().filter(|spec| spec.bus.is_some()).collect();
        assert_eq!(
            (stretches[0].start, stretches[0].duration),
            (1.0, 1.5),
            "the first two layers are one stretch"
        );
        let first = stretches[0].bus.as_ref().expect("a mix");
        assert_eq!(first.layers.len(), 2);
        assert_eq!(
            first
                .layers
                .iter()
                .map(|layer| layer.start)
                .collect::<Vec<_>>(),
            vec![1.0, 1.5],
            "heard in the order given"
        );
        assert_eq!(first.clips.len(), 1, "only the clip under it");
        assert_eq!((stretches[1].start, stretches[1].duration), (6.0, 1.0));
        assert_eq!(
            stretches[1].bus.as_ref().expect("a mix").clips[0].start,
            5.0
        );
        // No layer that does anything, nothing added.
        let mut idle = layer(0.0, 1.0);
        idle.strength = 0.0;
        assert_eq!(
            super::with_sound_layers(vec![tone_spec(path, 0.0, 2.0)], &[idle]).len(),
            1
        );
    }

    /// A stretch under a sound layer decodes to the mix with the layer
    /// over it - the tone taken away by the low-pass - for exactly its
    /// length, and silences a clip under it only where it covers.
    #[test]
    fn a_stretch_under_a_sound_layer_decodes_to_the_treated_mix() {
        let dir = std::env::temp_dir().join(format!("concat-stretch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let rate = super::PCM_RATE;
        let mut data = Vec::new();
        for index in 0..rate * 3 {
            let t = f64::from(index) / f64::from(rate);
            let value = (0.5 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
            data.extend_from_slice(&value.to_le_bytes());
            data.extend_from_slice(&value.to_le_bytes());
        }
        let source = dir.join("tone.wav");
        {
            let mut file = std::fs::File::create(&source).expect("creates");
            let mut writer = super::WavWriter::start(&mut file).expect("starts");
            writer.write(&mut file, &data).expect("writes");
            writer.finish(&mut file).expect("finishes");
        }
        let specs =
            super::with_sound_layers(vec![tone_spec(&source, 0.0, 3.0)], &[layer(1.0, 1.0)]);
        let stretch = specs
            .iter()
            .find(|spec| spec.bus.is_some())
            .expect("a stretch");
        let key = super::decode_key(stretch);
        let pcm = super::decode(stretch, &dir, &key, None).expect("mixes");
        let peak = (rate / 10..rate * 9 / 10)
            .map(|frame| pcm.sample(i64::from(frame), 0).abs())
            .fold(0.0_f32, f32::max);
        let frames = pcm.frames;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(frames, u64::from(rate), "a second, the stretch's length");
        assert!(peak < 0.05, "the tone came through at {peak}");

        let clip = super::ActiveClip {
            start: 0.0,
            duration: 3.0,
            volume: 1.0,
            volume_curve: super::Track::default(),
            fade_in: 0.0,
            fade_out: 0.0,
            pcm: std::sync::Arc::new(pcm),
            lead: 0,
            covered: std::sync::Arc::from(vec![(1.0, 2.0)]),
        };
        assert_eq!(super::gain_at(&clip, 0.5), 1.0);
        assert_eq!(super::gain_at(&clip, 1.5), 0.0, "the stretch plays here");
        assert_eq!(super::gain_at(&clip, 2.0), 1.0);
    }

    /// A cache holding `spec` decoded, as the decode workers leave it.
    fn cached(
        spec: &super::ClipSpec,
        project: &std::path::Path,
    ) -> std::collections::HashMap<String, super::CacheEntry> {
        let key = super::decode_key(spec);
        let pcm = super::decode(spec, project, &key, None).expect("decodes");
        std::collections::HashMap::from([(
            key,
            super::CacheEntry {
                pcm: std::sync::Arc::new(pcm),
                last_used: 0,
                reach: super::Reach::of(spec),
            },
        )])
    }

    /// Three seconds of a rising tone, so that every instant of it sounds
    /// unlike every other and a stretch played from the wrong place shows.
    fn rising_tone(dir: &std::path::Path) -> std::path::PathBuf {
        let rate = super::PCM_RATE;
        let mut data = Vec::new();
        for index in 0..rate * 3 {
            let t = f64::from(index) / f64::from(rate);
            let phase = 2.0 * std::f64::consts::PI * (200.0 * t + 100.0 * t * t);
            let value = (0.5 * phase.sin() * 32767.0) as i16;
            data.extend_from_slice(&value.to_le_bytes());
            data.extend_from_slice(&value.to_le_bytes());
        }
        let source = dir.join("rising.wav");
        let mut file = std::fs::File::create(&source).expect("creates");
        let mut writer = super::WavWriter::start(&mut file).expect("starts");
        writer.write(&mut file, &data).expect("writes");
        writer.finish(&mut file).expect("finishes");
        source
    }

    /// Both halves of a split clip play the moment the cut is made, from
    /// the span the whole clip had decoded, at the instant each half
    /// begins - and what each half's own decode then writes, a copy of that
    /// stretch, is what decoding it afresh gives. The half after the cut
    /// used to be silent until a decode of all of it had run: seconds to
    /// minutes on a long recording.
    #[test]
    fn a_split_clip_plays_at_once_from_the_span_it_was_cut_from() {
        let dir = std::env::temp_dir().join(format!("concat-split-{}", std::process::id()));
        let fresh = dir.join("fresh");
        std::fs::create_dir_all(&fresh).expect("a folder");
        let source = rising_tone(&dir);
        let whole = tone_spec(&source, 0.0, 3.0);
        let cache = cached(&whole, &dir);

        let mut after = tone_spec(&source, 1.25, 1.75);
        after.source_start = 1.25;
        let before = tone_spec(&source, 0.0, 1.25);
        let (key, lead) = super::stand_in(&cache, &after).expect("the whole stands in");
        assert_eq!(key, super::decode_key(&whole));
        assert_eq!(lead, 60_000, "the half after the cut, from the cut on");
        assert_eq!(
            super::stand_in(&cache, &before).map(|(_, lead)| lead),
            Some(0)
        );

        for half in [&before, &after] {
            let key = super::decode_key(half);
            let within = super::copy_source(&cache, half);
            assert!(within.is_some(), "a plain stretch is copied, not decoded");
            let copied = super::decode(half, &dir, &key, within).expect("copies");
            let decoded = super::decode(half, &fresh, &key, None).expect("decodes");
            assert!(
                copied.frames.abs_diff(decoded.frames) <= 1,
                "{} frames copied, {} decoded",
                copied.frames,
                decoded.frames
            );
            let worst = (0..copied.frames.min(decoded.frames) as i64)
                .map(|frame| (copied.sample(frame, 0) - decoded.sample(frame, 0)).abs())
                .fold(0.0_f32, f32::max);
            assert!(worst < 0.001, "the copy differs from the decode by {worst}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct Quiet;

    impl super::PlaybackEvents for Quiet {
        fn position(&self, _: f64) {}
        fn error(&self, message: String) {
            panic!("{message}");
        }
    }

    /// The engine with no decode workers and no output: what `set_clips`
    /// hands the mix stays put to be looked at, and what it queues waits.
    fn idle(cache: std::collections::HashMap<String, super::CacheEntry>) -> super::Playback {
        let (tx, _) = std::sync::mpsc::channel();
        super::Playback {
            tx,
            shared: std::sync::Arc::new(super::Shared::new()),
            events: std::sync::Arc::new(Quiet),
            cache: std::sync::Mutex::new(cache),
            tick: std::sync::atomic::AtomicU64::new(0),
            decoding: std::sync::Mutex::new(std::collections::HashSet::new()),
            specs: std::sync::Mutex::new(Vec::new()),
            project: std::sync::Mutex::new(None),
            sweeping: std::sync::atomic::AtomicBool::new(true),
            queue: std::sync::Arc::new(super::DecodeQueue {
                jobs: std::sync::Mutex::new(std::collections::VecDeque::new()),
                available: std::sync::Condvar::new(),
            }),
            last_active: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            fine: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The engine itself, as the window drives it: a clip decoded, then
    /// split. Both halves are in what the mix plays the moment the split is
    /// handed over, before any decode of theirs has run, each from where it
    /// begins in the whole; the decodes are queued all the same, so each
    /// half comes to have a span of its own.
    #[test]
    fn the_engine_plays_both_halves_of_a_split_the_moment_it_is_made() {
        let dir = std::env::temp_dir().join(format!("concat-engine-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let source = rising_tone(&dir);
        let whole = tone_spec(&source, 0.0, 3.0);
        let playback = std::sync::Arc::new(idle(cached(&whole, &dir)));
        playback.set_clips(dir.clone(), vec![whole.clone()]);
        assert_eq!(super::locked(&playback.last_active).len(), 1);

        let before = tone_spec(&source, 0.0, 1.25);
        let mut after = tone_spec(&source, 1.25, 1.75);
        after.source_start = 1.25;
        playback.set_clips(dir.clone(), vec![before, after]);
        let playing: Vec<(f64, i64)> = super::locked(&playback.last_active)
            .iter()
            .map(|clip| (clip.start, clip.lead))
            .collect();
        assert_eq!(playing, vec![(0.0, 0), (1.25, 60_000)]);
        assert_eq!(
            super::locked(&playback.queue.jobs).len(),
            2,
            "both decodes queued"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What may stand in, and what may be copied. The same file under a
    /// filter is the same sound under that filter, so it stands in, but a
    /// filter carries what came before the cut into the stretch after it,
    /// so it is decoded all the same; another filter, another speed or a
    /// stretch the span never reached is another sound. A span reaching
    /// only part of the way plays where it reaches.
    #[test]
    fn only_the_same_sound_stands_in_and_only_a_plain_one_is_copied() {
        let dir = std::env::temp_dir().join(format!("concat-stand-in-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let source = rising_tone(&dir);
        let mut filtered = tone_spec(&source, 0.0, 2.0);
        filtered.chain = "lowpass=f=2000".to_owned();
        let cache = cached(&filtered, &dir);

        let mut half = filtered.clone();
        half.duration = 1.0;
        half.source_start = 1.0;
        assert_eq!(
            super::stand_in(&cache, &half).map(|(_, lead)| lead),
            Some(48_000)
        );
        assert!(
            super::copy_source(&cache, &half).is_none(),
            "filtered: decoded"
        );

        let mut other = half.clone();
        other.chain = "highpass=f=2000".to_owned();
        assert!(super::stand_in(&cache, &other).is_none(), "another filter");
        let mut faster = half.clone();
        faster.speed = 2.0;
        assert!(super::stand_in(&cache, &faster).is_none(), "another speed");
        let mut later = half.clone();
        later.source_start = 2.5;
        later.duration = 0.5;
        assert!(super::stand_in(&cache, &later).is_none(), "never reached");

        // Out past the span: it plays the second it has, then waits.
        let mut longer = filtered.clone();
        longer.source_start = 1.0;
        longer.duration = 2.0;
        assert_eq!(
            super::stand_in(&cache, &longer).map(|(_, lead)| lead),
            Some(48_000)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Times what a cut costs the half after it before it sounds, by hand:
    /// its own decode as before, against the copy and the stand-in now.
    /// `CONCAT_SPLIT_PROBE` names a long recording; `CONCAT_SPLIT_AT` the
    /// cut, in seconds (120 by default).
    #[test]
    #[ignore = "a probe"]
    fn split_timing() {
        let Some(path) = std::env::var_os("CONCAT_SPLIT_PROBE") else {
            return;
        };
        let cut: f64 = std::env::var("CONCAT_SPLIT_AT")
            .ok()
            .and_then(|at| at.parse().ok())
            .unwrap_or(120.0);
        let path = std::path::PathBuf::from(path);
        let length = concat_media::probe(&path)
            .expect("probes")
            .duration
            .expect("a length")
            .as_f64();
        let dir = std::env::temp_dir().join(format!("concat-split-timing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fresh")).expect("a folder");
        let whole = tone_spec(&path, 0.0, length);
        let started = std::time::Instant::now();
        let cache = cached(&whole, &dir);
        eprintln!(
            "the whole {length:.0} s clip decoded in {:?}",
            started.elapsed()
        );

        let mut after = tone_spec(&path, cut, length - cut);
        after.source_start = cut;
        let key = super::decode_key(&after);
        let started = std::time::Instant::now();
        let standing = super::stand_in(&cache, &after);
        eprintln!(
            "after the cut at {cut} s: a stand-in found in {:?}",
            started.elapsed()
        );
        assert!(standing.is_some());
        let started = std::time::Instant::now();
        super::decode(&after, &dir.join("fresh"), &key, None).expect("decodes");
        eprintln!(
            "  its own decode, as every cut ran it: {:?}",
            started.elapsed()
        );
        let started = std::time::Instant::now();
        super::decode(&after, &dir, &key, super::copy_source(&cache, &after)).expect("copies");
        eprintln!("  its copy now: {:?}", started.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_data_chunk_past_the_headers() {
        let bytes = wav(8, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let (start, length) = wav_data_range(&bytes).expect("valid wav");
        assert_eq!(length, 8);
        assert_eq!(&bytes[start..start + length], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn a_placeholder_data_size_means_the_rest_of_the_file() {
        // What the wav muxer writes to a pipe: it cannot seek back to patch.
        let bytes = wav(u32::MAX, &[9, 9, 9, 9]);
        let (start, length) = wav_data_range(&bytes).expect("valid wav");
        assert_eq!(length, 4);
        assert_eq!(start, bytes.len() - 4);
    }

    #[test]
    fn a_stated_size_is_clamped_to_the_file() {
        // A truncated decode must read short, not out of bounds.
        let bytes = wav(1000, &[1, 2]);
        assert_eq!(wav_data_range(&bytes).map(|(_, length)| length), Some(2));
    }

    #[test]
    fn refuses_files_that_are_not_wav() {
        assert_eq!(wav_data_range(b""), None);
        assert_eq!(wav_data_range(b"RIFFxxxxJUNK"), None);
        assert_eq!(wav_data_range(&[0u8; 64]), None);
    }

    #[test]
    fn the_sweep_removes_the_oldest_dead_files_first_and_never_live_ones() {
        use std::collections::HashSet;

        let directory = std::env::temp_dir().join(format!(
            "concat-sweep-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0),
        ));
        std::fs::create_dir_all(&directory).expect("scratch dir");

        // Three 4-byte caches, written oldest-first so mtimes order them.
        for name in ["old", "live", "new"] {
            std::fs::write(directory.join(format!("{name}.wav")), [0u8; 4]).expect("writes");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let live: HashSet<String> = ["live".to_owned()].into();

        // Budget for two files: only the oldest dead file goes; the live one
        // survives despite being older than "new".
        let doomed = sweep_plan(&directory, &live, 8).expect("plans");
        let names: Vec<_> = doomed
            .iter()
            .filter_map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .collect();
        assert_eq!(names, vec!["old.wav"]);

        // Inside budget: nothing goes.
        assert_eq!(
            sweep_plan(&directory, &live, 1024).expect("plans"),
            Vec::<std::path::PathBuf>::new()
        );

        // A directory that does not exist yet is nothing to sweep, not a
        // panic - the first decode has simply not happened.
        assert!(sweep_plan(&directory.join("missing"), &live, 8).is_none());

        let _ = std::fs::remove_dir_all(&directory);
    }
