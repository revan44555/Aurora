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
