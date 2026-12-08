# Aurora Android performance roadmap

This document records the current implementation boundaries and the order in which performance work should be measured and changed. It is intentionally conservative: a performance change is not considered an improvement until it has a repeatable before/after measurement on the same device and media.

## Current implementation verified in source

### Preview, decoding and timeline

- `concat-media/src/pool.rs` has a byte-budgeted LRU source-frame cache, a separate treated-frame cache, and up to three warm readers per file/level.
- `concat-media/src/prefetch.rs` prioritizes playback and filmstrip work over lower-priority artwork/proxy jobs. Background work leaves a worker available for interactive work.
- `concat-host/src/preview.rs` owns the paused preview monitor and can clear its frame/reader state. The GPU-backed monitor path is conditional on the `gpu` feature.
- The Android preview currently obtains a Rust `Picture` containing RGBA bytes and converts/copies those bytes into an Android `Bitmap` in `engine/Engine.kt`. This is a measurable CPU/memory-copy boundary; it is not evidence that a zero-copy path is safe or supported on every device.
- `EditorScreen.kt` already contains a scrub timing meter. Reuse and extend existing measurements rather than adding a second competing telemetry system.

### Memory

- `concat-host/src/memory.rs` reads physical memory once and supplies a machine-sized basis for cache budgeting.
- The decoder pool closes idle readers periodically from the Android engine initialization path.
- `CapCraftApplication.onTrimMemory` previously cleared the native preview monitor only at `TRIM_MEMORY_UI_HIDDEN`. It now also reacts from `TRIM_MEMORY_RUNNING_LOW`, logs a compact memory-pressure snapshot, and asynchronously calls the existing native `trimMemory()` entry point.
- The trim operation releases the preview monitor's reclaimable cache/readers. It does not change project data, source media, export output, or persistent files.
- CPU frame-cache and GPU texture-cache budgets are not yet demonstrated to share one global Android memory budget. Do not claim that they do.

## Prioritized implementation plan

### 1. Measurement first

Build a repeatable baseline before changing decode, rendering, or cache policies.

- Added: a separate `:macrobenchmark` `com.android.test` module targets the optimized `:app` release variant. It currently measures cold and warm app startup with five iterations each. The release manifest is `profileable` for shell-driven traces but remains non-debuggable.
- Run from `src/crates/capcraft-android/android/` on a physical Android 10+ device with the repository's Rust/NDK/mobile dependencies installed: `./gradlew :macrobenchmark:connectedCheck`.
- Current scope limitation: startup tests measure Activity first-display startup; they do not yet measure engine-ready time, project opening, scrubbing, preview latency, or export. Those scenarios need stable test projects and explicit UI synchronization before they can produce trustworthy measurements.
- Record frame timing (frame time / jank), startup time, memory (Java, native and process PSS), and battery/thermal state.
- Add Rust spans/counters around probe, decode, cache hit/miss/eviction, prefetch queue wait, composition, and export stages. Keep high-frequency per-frame logging disabled in normal release builds.
- Store device model, Android build, ABI, media properties, project complexity, resolution, frame rate, and warm/cold cache state with each run.
- Use at least one lower-memory physical device and one current mid/high-tier device. Emulators are useful for functional tests, not final codec/GPU performance claims.

### 2. Memory pressure and cache budgets

- Implemented: release preview cache state on Android's early `TRIM_MEMORY_RUNNING_LOW` callback, not only when the UI is hidden. A compact snapshot records Java heap, native heap, available system memory, and the trim level.
- Next, expose read-only CPU frame-cache and GPU texture-cache current/budget/high-water metrics.
- Derive a coordinated budget from Android's app memory class and measured process headroom, with conservative defaults and a hard ceiling.
- Keep export working memory separate from evictable preview cache accounting.
- Test repeated open/scrub/close cycles, low-memory callbacks, large stills, 4K footage, and export while the preview cache is warm.
- Do not aggressively shrink cache sizes until benchmark data shows memory pressure or OOM risk; too-small caches can increase decode churn and worsen preview latency.

### 3. Thermal and sustained-export policy

- Implemented: the Application registers an Android `PowerManager` thermal-status listener (minSdk 29) and records status transitions under `AuroraThermal`. This is observational only; it does not change export or preview scheduling.
- Next, correlate thermal transitions with export duration, preview frame time, CPU/GPU load, and battery state on physical devices.
- Only after that correlation and physical-device tests, consider reducing nonessential background proxy/thumbnail work and preview refresh frequency while export is active and the device is thermally constrained.
- Never silently lower the user's requested export resolution, frame rate, or quality. Any export-quality change must be explicit.
- Restore normal background scheduling after export and thermal recovery; test cancellation and app background/foreground transitions.

### 4. Decoder-to-GPU zero-copy feasibility

- Current Android bridge transfers RGBA bytes into a `Bitmap`; the native preview module also has a conditional WGPU texture path, but that alone does not prove Android hardware-buffer interop.
- Prototype `AHardwareBuffer` import/export and synchronization separately from the production preview.
- Verify format, stride, plane layout, color space, fence ownership, lifetime, and device/driver support.
- Compare end-to-end latency and memory bandwidth against the existing byte-array/Bitmap path on multiple GPUs.
- Keep the existing path as fallback. Do not replace it until the prototype passes correctness, lifecycle, and device-coverage tests.

### 5. Timeline and preview

- Extend the existing scrub meter with p50/p95/p99 latency, requested frame size, cache outcome, decode time, and stale-frame/drop counts.
- Separate UI recomposition/layout time from native decode and composition time.
- Benchmark long timelines, many overlays, animated/keyframed clips, high-resolution media, rapid direction changes, and cold cache.
- Optimize only the measured bottleneck. Preserve newest-request-wins behavior and the priority reserve for interactive playback.

### 6. HDR and 10-bit

- The project model and render path already carry color-space information and the media layer has deep-frame handling.
- The Android `Picture.of` bridge currently converts non-8-bit frames to 8-bit RGBA by taking the high byte of each 16-bit sample. This is a precision-reducing boundary and must be addressed before claiming end-to-end 10-bit preview.
- Audit decoder output formats, transfer functions, tone mapping, surface/texture formats, export metadata, and display capabilities independently.
- Add HDR/10-bit support only with test clips and verified device decoder/display coverage; preserve a correct SDR fallback.

## Verification rules

- Compare before/after on the same physical device, OS build, media, project, power mode, and cache state.
- Report median and tail latency, not only averages.
- A change is not complete because it compiles: it must pass functional tests and show no regression in playback, scrubbing, export correctness, or memory stability.
- Keep the existing Android application ID, Rust/Kotlin bridge contracts, and release reproducibility behavior unchanged unless a separately reviewed change requires otherwise.
- Baseline Profile generation/packaging is currently disabled by an explicit reproducible-build rule in `app/build.gradle.kts`. Revisit that deliberately as a separate release-artifact decision; do not enable it as an incidental benchmark dependency.


### Macrobenchmark module usage

The benchmark test source and test-only dependencies live in a separate `:macrobenchmark` module. It targets the app's existing optimized `release` variant; the app itself adds only the ProfileInstaller runtime prerequisite. The app includes AndroidX ProfileInstaller 1.4.1 so Macrobenchmark can manage profiling state and shader-cache operations; this does not add a Baseline Profile or enable profile packaging. No extra app build type or Baseline Profile plugin has been enabled.

From `src/crates/capcraft-android/android/`:

```sh
./gradlew :macrobenchmark:tasks
./gradlew :macrobenchmark:connectedCheck
```

Run on a physical device (not an emulator) with adequate battery and a stable thermal state. The target app's release build invokes the Rust/NDK build, so prepare the same mobile build environment documented by `src/scripts/mobile-env.sh`. Macrobenchmark output includes startup timing distributions and Perfetto traces. The current tests deliberately use only Android's launch-start measurement; they do not claim to measure the asynchronous Rust engine becoming ready. Do not compare results across different devices, OS builds, power modes, or media/project states.

The release-only manifest at `app/src/release/AndroidManifest.xml` declares `<profileable android:shell="true" />`, permitting shell profiling for the benchmark target while keeping the release app `debuggable=false`. The debug manifest remains unchanged. This is required for representative Macrobenchmark traces and does not turn on app debugging. Baseline Profile generation remains disabled to preserve the repository's explicit reproducible-build policy.

## Follow-up hardening and acceptance criteria

This section records the source-level fixes made after the initial audit and the remaining work that requires a device or media fixture. It deliberately separates build-safety fixes from performance hypotheses.

### Build and packaging hardening (implemented)

- Android ABI input is now validated: empty, duplicate, and unsupported ABI lists fail during configuration instead of producing a partial APK.
- sherpa-onnx runtime libraries are resolved per requested ABI. A build fails with an actionable error when an ABI's runtime directory or its shared libraries are missing; it no longer silently packages only arm64 while claiming another ABI.
- SHERPA_ONNX_LIB_DIR remains compatible with the mobile script's single-ABI output (the ABI directory). A multi-ABI build can point it at the jniLibs root containing arm64-v8a/, x86_64/, etc.
- src/scripts/sherpa-mobile.sh keeps its disk-saving single-ABI behavior by default. Set SHERPA_KEEP_ALL_ABIS=1 when preparing more than one Android ABI, then build with -Pcapcraft.abis=arm64-v8a,x86_64 and point SHERPA_ONNX_LIB_DIR at the shared jniLibs root. Generate each ABI's native runtime with the matching Android target.
- Release artifacts no longer fall back to the debug signing key. A release artifact requires a real keystore plus all four CAPCRAFT_* signing environment values, or an explicit -Pcapcraft.unsigned=true. This prevents accidental debug-signed release APKs and preserves deliberate unsigned distribution workflows.
- For a local unsigned Macrobenchmark build, use:
  ./gradlew -Pcapcraft.unsigned=true :macrobenchmark:connectedCheck
  A release pipeline should provide the release keystore and credentials instead; do not store those secrets in the repository.

### Memory policy: partially implemented; shared live accounting remains open

The Android app now passes `ActivityManager.getMemoryClass()` to Rust before native engine initialization through `AURORA_APP_MEMORY_LIMIT_BYTES`. The current policy has three coordinated *ceilings*, not one live allocator:

1. The CPU frame-cache plus retained-still allowance is capped at one quarter of the app memory class. The frame cache receives 8/9 of that allowance and retained stills 1/9; the machine-RAM policy remains the fallback for non-Android callers.
2. The GPU texture pool is independently capped at one eighth of the app memory class, clamped to 16–64 MiB, and also respects the adapter-class ceiling.
3. On Android `onTrimMemory(RUNNING_LOW)` and stronger signals, the app logs available memory, Java heap and native heap, then asks the native preview monitor to release reclaimable cache/reader state.

This is safer than the former independent large defaults, but it is not yet a global process allocator. Decoder/FFmpeg working sets, in-flight export frames, Android Bitmaps, thumbnails, AI models and GPU allocations are not all charged to a single live counter. The trim hook also performs a full preview-cache trim; it does not yet scale future cache budgets according to the exact trim level.

Next steps:

1. Add read-only current/peak/estimated bytes by owner: source frames, treated frames, retained stills, GPU textures/readback, decoder buffers, encoder queues, Android Bitmap previews, thumbnails/waveforms and model caches.
2. Keep measured allocations distinct from estimated third-party decoder/GPU allocations; do not claim exact global usage where the API cannot expose it.
3. Introduce a process-level pressure snapshot and priority policy. Preserve active playback/export resources; trim speculative prefetch and cold preview caches first. Never evict resources referenced by in-flight GPU/encoder work.
4. Map Android trim levels to bounded pressure states and adjust future cache ceilings conservatively, without doing expensive work on the callback/UI thread.
5. Validate repeated editor open/close, 4K timelines, large stills, concurrent export, low storage, and injected trim callbacks on low-memory physical devices.

Acceptance: no OOM/process kill or project/media loss; no unbounded cache growth; no in-flight resource eviction; stable PSS after warm-up; and no material p95/p99 preview or export regression. Deterministic policy tests are present, but exact-current-SHA CI and low-memory device calibration remain required.

### Startup, editor and native-engine observability

The existing Macrobenchmark's startActivityAndWait() measures the first rendered Activity frame. It does not prove that asynchronous Rust initialization or NativeContext.start() has completed. Android's startup metric distinguishes initial display from full display; the app must signal full display only when the user-visible editor state is genuinely ready.

Add stable, test-only synchronization points for:
- application first frame;
- Rust library loaded and engine initialization completed;
- project metadata and timeline model ready;
- first correct preview frame rendered;
- first scrub request completed;
- export started and completed.

Use trace sections/counters rather than high-frequency release logging. Add journeys for cold/warm startup, project open, rapid forward/backward scrubbing, playback, long timelines, many overlays, waveform/filmstrip generation, and export. Persist device model, Android build, ABI, media codec/properties, project complexity, resolution/FPS, cache state, compilation mode, and thermal state with each run.

Report median plus p90/p95/p99 and sample count. For frame delivery, track requested-vs-presented frame age, stale-frame drops, decode time, composition time, queue wait, cache hit/miss/eviction, and UI frame overrun. Keep UI recomposition/layout separate from Rust decode/composition so an optimization targets the actual bottleneck.

### Thermal policy: measurement gate

Thermal status is currently observational, which is the correct default. Do not reduce the user's export resolution, frame rate, or quality automatically. First correlate thermal transitions with sustained export duration, preview frame time, CPU/GPU load, battery drain, and background queue delay on representative devices. Only then consider pausing/reducing nonessential proxy, artwork, or thumbnail work. Playback and explicit user actions retain priority. Restore background scheduling after recovery and test cancellation/background transitions.

### Preview pixel format, HDR and zero-copy

- The current Android Bitmap bridge reuses a same-sized mutable bitmap, which avoids repeated bitmap allocation, but still copies RGBA bytes into Android-managed pixel memory.
- The Rust Picture.of path reduces 16-bit channel samples to 8-bit RGBA. This is not an end-to-end 10-bit/HDR preview path.
- Keep SDR rendering as a verified fallback. Before advertising HDR/10-bit, test decoder pixel formats, transfer functions, primaries, range, tone mapping, Android surface/texture formats, display capability, export metadata, and representative HDR test clips.
- Treat AHardwareBuffer/GPU interop as a separate prototype. Validate stride, format, plane layout, color space, fence ownership, lifetime, device/driver support, and fallback behavior. Do not remove the current Bitmap path until correctness and end-to-end performance improve on multiple devices.

### CI and regression gates

- Run Rust unit tests, formatting, clippy, Android debug/release compilation, and ABI packaging checks in CI.
- Ensure media-dependent tests do not silently skip in the primary media test job: provision CAPCRAFT_TESTMEDIA, report skipped tests, and keep a separate no-media job if useful.
- Run Macrobenchmark on physical devices for performance claims; emulator results are functional diagnostics only.
- Store Macrobenchmark JSON and Perfetto traces as CI artifacts. Compare against the same device/OS/media baseline and flag statistically meaningful regressions rather than single noisy runs.
- Add a release artifact inspection step that verifies expected libcapcraft_android.so and sherpa runtime libraries exist under every packaged ABI, and verifies release signing identity or the explicit unsigned mode.

### Change discipline

Do not combine cache-policy changes, renderer changes, and scheduler changes in one patch. Keep each optimization independently revertible. Preserve the application ID, UniFFI contracts, project serialization, timeline semantics, undo/redo, export output, and existing playback/scrub priority. A change is accepted only after functional correctness, memory stability, and before/after measurements on the same physical device and test media.


### Review follow-up corrections

- The Android app currently prepares sherpa-onnx only for arm64-v8a and x86_64. The Gradle ABI allowlist therefore excludes armeabi-v7a rather than advertising an ABI for which the preparation script has no target.
- The release-artifact task-graph guard also matches Android's package task suffixes (for example, packageReleaseBundle), not only task names ending exactly in Release.
- When preparing multiple ABIs, the upstream archive is extracted on each script invocation. Optional sherpa JNI/C++ wrapper libraries are therefore removed from every extracted ABI directory on every invocation, not only the ABI selected by that invocation.


### Preview performance implementation update (December 2026)

The following source-level changes have been pushed directly to `main`. They improve diagnosis and remove one avoidable scheduling cost; they are not yet a claim of measured device-side FPS improvement.

- Rust preview timing now separates plan construction, source resolution/decode, and pixel composition. Slow-frame records include source and treated cache occupancy/budgets, hit/miss counters, LRU evictions, decode-call duration, seek duration, scheduler queue depth by priority, worker utilization, and observed queue wait.
- The frame cache exposes read-only source/treated byte budgets and usage. Cache miss and LRU eviction counters are covered by a focused cache test.
- Scheduler jobs record enqueue instants. A read-only snapshot exposes pending jobs for playback, filmstrip, poster, waveform, artwork and proxy lanes, running jobs, worker count, average queue wait and maximum observed wait. A test holds a worker busy and verifies queue depth and wait reporting.
- Android playback summaries split native-engine request time from RGBA-to-Bitmap copy time. They also report deadline misses, display cadence misses, prepared-frame reuse, on-demand frame renders, first-frame latency and the timeline frame budget. Scrub summaries now separate engine time from Bitmap-copy time.
- Android playback summaries sample process CPU time, PSS, Java heap use/limit, native heap allocation, ART GC count/time, thermal status and Compose frame-clock overruns. System-wide sampling is limited to the two-second summary interval rather than run on every frame.
- Playback preview resolution now adapts only while playback is active, in one-second windows: it drops a whole rung (1.0, 0.7, 0.5, like a player's own half-resolution switch) on measured render deadline pressure, and climbs a rung only after two consecutive windows with sustained headroom, so a brief lull does not flap the size. The paused preview still renders at full resolution, while the last measured playback scale is retained across pause/resume, configuration changes and app launches - the measured value lands in the app's settings, and only when playback itself proved the deadline missed, so a device that keeps up never leaves full resolution - and a known-slow device does not repeat the full-resolution warm-up. A resized preview starts the scale over. The export settings and exported output dimensions/quality are not changed by this policy.
- The Android session no longer creates a new operating-system thread for each preview prefetch request. Prefetch scheduling runs inline and actual decoding remains on the shared bounded scheduler workers; a slow scheduling call emits a diagnostic event.
- GPU asynchronous readback now submits the command buffer before calling `map_async`, preventing a pending CPU mapping from blocking a queue submission. The readback-ring regression test now also collects a frame, reuses its unmapped staging slot while two other frames remain in flight, and verifies ordered output.
- Android export recovery now tries a fresh default adapter after the first device loss, then explicitly tries the OpenGL ES backend after a second loss before attempting a software adapter. This gives Android a hardware fallback path on devices without a software WGPU adapter.
- The compositor's compiled GPU pipelines are now persisted between launches (`concat-render/src/pipeline_cache.rs`): wgpu's pipeline cache is loaded from, and rewritten to, one file under the folder the application names in `AURORA_PIPELINE_CACHE_DIR` (the Android application points it at its own cache directory). The feature is requested on Vulkan adapters only, so GL and other backends are unchanged, and wgpu re-validates the bytes against the adapter and its own format, falling back to default caching when they do not match. The first launch is handed an empty cache, so it compiles and records as before - the gain starts from the second launch, which is warm. Besides the pipelines built at open, each lazily compiled package shader or transition rewrites the file, so a launch that used a new effect also warms it for the next one.
- While the playhead is at rest and the device is known to have missed its deadline before, the Android preview now renders the instant playback will start from at the size and in the motion playback will ask for (the remembered scale), so pressing play starts on treated-cache hits instead of cold decodes, and the playback-ahead prefetch is queued while there is no deadline to miss. A `preview.warmup` diagnostic records each warm render; a full-scale rest has nothing left to warm and stays as it was.
- The scrub copy writer now rests its decoding while a playback is running: every preview frame request records whether it is a playback's, and the writer holds its next frame for a bounded rest (25 ms between frames, at most 3 s in all) whenever one is, because two hardware decoders on one phone share the device and its bandwidth - measured playback beside a writing copy ran about forty percent slower in its first window. After the rest budget, or once no playback is running, the copy grinds on and finishes as before.
- The release workflow now installs Mesa's Vulkan driver and runs the asynchronous readback/reuse and explicit GL-backend render/readback regression test with adapter availability required before the Android APK build.
- Play now warms the codec before the player's clock starts: the preview's at-rest render records the size playback will ask at, and starting a playback renders that first instant at that size in the playing motion before `play()` runs, so the cold decoder open a new file pays (measured 140-190 ms in device logs) costs a beat of still picture instead of the frames the first window drops. The decode-ahead prefetch that follows the first playing frame then starts on a warm decoder.
- The preview render loop is no longer restarted by every edit. The paused preview collects the playhead and the timeline revision together (latest wins, one render in flight), so dragging an adjust slider re-pictures the newest state continuously instead of tearing the render down per patch - which overlapped engine frames on every drag step and read as a frozen picture - and an edit made while a playback runs keeps the playback loop alive instead of stopping it.
- Adjust drags no longer send one engine patch per slider tick. The newest knob values are held and sent about ten times a second, with one more send when the drag ends, folding into the same undo gesture as before; the command queue, the save scheduling and the preview recomposition all follow the same reduced rate.
- While a knob is being dragged, the paused preview follows it at playback's measured scale rather than full resolution, and returns to full resolution when the drag ends: a drag that re-pictures faster than the engine can render full size now reads as a live picture instead of a frozen one. A device that never dropped a playback rung keeps full resolution during drags as before.
- An export that stalls on Android's own software encoder component (the hardware chip having refused to open at all) now goes one more pass on the component it never had to use, instead of ending; the stall was reported as `the encoder took no frame for 10 seconds` with no retry, because recovery only recognised stalls on the hardware encoder. The component that went quiet is never asked again, and a second stall still ends the export with its reason.
- A run that dies with the editor open - a crash, a freeze - is now noticed on the next launch: the editor marks its session open, unmarks it on a clean close or on the app's leaving for the background (where it saves anyway), and the home screen says once what was open and that the edits were saved, the engine having written every change a moment after it was made.

#### Validation still required

- The latest main-branch release workflow runs have been cancelled while subsequent commits were pushed. No successful APK build or test result has been confirmed for this change set yet.
- Run Rust formatting, unit tests and clippy; build Android debug and release variants; verify the APK ABI and signer. A green compilation is a prerequisite, not a performance result.
- On the same physical devices and media fixtures, compare before/after preview FPS and p50/p95/p99 frame latency, first-frame latency, scrub latency, CPU/PSS/GC/thermal state, cache hit/miss/eviction, scheduler queue wait and export duration.
- Verify playback scaling changes do not cause visible instability, image flicker or repeated resolution oscillation; verify pause/resume and project/revision changes restore the expected preview size.
- Verify the synchronous prefetch scheduling call remains comfortably below the frame budget under long timelines and many clips. If it does not, move the planning work to a bounded, reusable scheduling path rather than returning to one OS thread per frame.
- Do not reduce the frame-cache budget, change decoder seat limits, replace the Android Bitmap transfer path, or remove the existing GPU/CPU fallback until measurements identify the relevant bottleneck and multi-device correctness tests pass.
