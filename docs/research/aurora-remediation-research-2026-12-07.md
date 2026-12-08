# Aurora — remediation research and recommended solutions

- Research date: 2026-12-07
- Repository: https://github.com/revan44555/Aurora
- Target branch: `main`
- Source revision researched: `913290b96dd8955b52b27c1304bac9c1055f3a31`
- Evidence baseline: `cf3794ff9baa42a9a538d37516dc4f4b634e02f4` deep-audit report and current source files on main
- Scope: R1–R10 in `aurora-deep-audit-2026-12-07.md`
- This document began as a solution design. Implementation progress and the exact validation evidence are recorded at the end; proposed work is not marked complete without a successful exact-SHA test.

## Executive recommendation

Do not combine all remediations into one risky rewrite. Recommended order:

1. Restore reliable CI evidence and release gates.
2. Make media import crash-safe and cancellation-observable.
3. Add repeatable device benchmarks before changing preview, memory or GPU policy.
4. Introduce a coordinated, observable memory budget.
5. Reduce NV12 per-frame resource churn only after profiling.
6. Rework slow-frame diagnostics around actual playback deadlines; keep offline export throughput as a separate metric.
7. Evaluate a GPU-to-MediaCodec Surface backend as a separate prototype, not a replacement for the current encoder path.
8. Correct research metadata and preserve evidence snapshots.

## R1 — CI and release verification

### Recommended design

Split validation from release packaging:

- A fast `verify` workflow runs on every relevant push to `main`, pull request, and manual dispatch.
- Keep the release workflow responsible for signed APK packaging and release artifacts.
- The verify workflow should have explicit jobs: Rust unit/regression tests, Android Gradle compile/package checks, native ABI/link checks, and artifact/signature checks where applicable.
- Use stable, uniquely named checks; make failures visible in job summaries.
- Use `concurrency.cancel-in-progress: false` for expensive GPU/export regression jobs so a newer commit does not cancel the only evidence for an earlier commit.
- Retain test logs, test summaries, APKs, toolchain versions, runner OS, and commit SHA as artifacts.
- Add a scheduled/manual full validation job for broader workspace tests; avoid running the entire expensive suite on every documentation-only change.

### Important repository-specific constraints

The current release workflow deliberately runs selected NV12/GPU/export regression filters before building the APK. Preserve these tests. Do not replace them with a generic workspace test that omits their environment variables or software GPU requirements.

The workspace has known rustfmt drift. A repository-wide `cargo fmt --all -- --check` was already tried and failed on unrelated files. Do not reintroduce that as a release blocker until the baseline is cleaned. First use targeted formatting checks for touched packages/files, then progressively clean the workspace.

Branch protection is currently disabled. Required status checks are useful for PR merges, but do not pretend they block direct pushes if the workflow continues to write straight to `main`. If direct-to-main remains the working rule, the immediate practical control is a non-cancelled post-push verify workflow plus a documented rule that no optimization is considered complete until its exact commit has a successful run. A required-check policy can be added if the repository later adopts PR merges.

### Tests and acceptance

- Push a no-op/test-only commit and verify a run starts on the expected SHA.
- Verify all jobs finish with `success`; check the exact SHA on each check-run.
- Intentionally break a small isolated test in a disposable CI-only test commit or test fixture to prove failure propagation; do not land a broken production main.
- Verify an APK artifact exists, its signature validates, and its version/ABI match the workflow summary.
- Verify a cancelled or skipped run is never displayed as a pass.
- Release gate: all required jobs successful for the exact release SHA, not merely a previous commit.

## R2 — Media import cancellation, heartbeat and queue isolation

### Root cause

Kotlin coroutine cancellation is cooperative. Calling `ensureActive()` before and after `InputStream.read()` does not interrupt a read that is currently blocked. `runInterruptible` interrupts the executing thread, but it only solves the problem if the underlying blocking operation responds to interruption. A cloud-backed or third-party ContentProvider is not guaranteed to do so.

The current `mediaIo = Dispatchers.IO.limitedParallelism(1)` also means one stuck provider read can hold the only media-import lane.

### Recommended design

Use three cooperating mechanisms rather than relying on one timeout:

1. **Provider cancellation:** where supported, open through `ContentResolver.openAssetFileDescriptor(uri, "r", cancellationSignal)` and create an auto-closing input stream from its descriptor. Register coroutine cancellation to cancel the `CancellationSignal` and close the descriptor/stream. Keep a fallback path for providers that do not support an asset descriptor.
2. **Bounded concurrency:** replace the single global import lane with a small bounded import scheduler (initially two concurrent imports, configurable for testing). Use a semaphore or fixed worker pool so a large batch cannot create unbounded concurrent streams or file writes. Keep engine command serialization separate.
3. **Independent heartbeat:** a coroutine on a separate dispatcher reports elapsed time and the last completed phase while the copy worker is blocked. It must not claim bytes are progressing if no read has completed. Emit events such as `media_import.read_stall` with elapsed duration and bytes copied, rate-limited to avoid log spam.

Use `runInterruptible` only as an additional best-effort measure around blocking calls known to respond to interruption. Do not treat it as the cancellation guarantee.

Keep instrumentation phase-specific: metadata query, MIME lookup, descriptor open, read, write, flush/sync, commit, and project index. Record bytes only after successful writes. Avoid logging URI, path, display name or provider-supplied text.

### Failure and race handling

- Cancellation can occur while a read is blocked, while a write is blocked, after the last byte, during sync, or during commit.
- Closing the stream from a cancellation callback can race with the read thread; make cleanup idempotent and preserve the original cancellation exception.
- Some providers may ignore `CancellationSignal` or descriptor close; the heartbeat should expose this as a provider stall, not silently label it as a cancelled read.
- Do not delete a file while a still-running worker may continue writing to it. Join/stop the worker and close its descriptor before cleanup.
- A timeout should not silently discard an import; it should return a typed failure and leave no committed partial asset.

### Tests and acceptance

Create deterministic fake ContentProviders / InputStreams:
- immediate local file;
- slow but progressing stream;
- stream that blocks until closed;
- stream that ignores thread interruption;
- stream that throws after N bytes;
- zero-byte file;
- cancellation at each copy phase;
- multiple imports where one provider stalls and another finishes;
- large file and cloud-backed provider on physical Android devices.

Acceptance:
- A blocked read produces a stall event at the configured interval.
- Cancelling a cooperative provider closes it and terminates within a bounded target.
- A non-cooperative provider is observable; unrelated import work can still proceed within the configured concurrency limit.
- No partial final media file or project-index entry remains after failure/cancellation.
- Import throughput and P95 completion time do not regress materially for normal local files.

## R3 — Crash-safe media commit

### Recommended design

Do not stream bytes directly into the final media filename. Use a two-phase import:

1. Select a collision-safe final name and reserve it with a sidecar reservation marker (or another atomic name-allocation primitive).
2. Stream into a same-directory temporary file / Android `AtomicFile` staging target.
3. Flush and sync the file descriptor; close the input and output resources.
4. Validate basic invariants (copied byte count, non-empty if the format requires it, optional container sniffing; do not decode the whole video on the import thread).
5. Commit with an atomic same-filesystem rename/AtomicFile `finishWrite`.
6. Only after the media commit succeeds, update the project import index.
7. Remove reservation metadata in a finally block.

Android's `AtomicFile` is explicitly designed to write a new file, sync it, and commit it in place. It does not provide file locking; Aurora must keep its own per-destination reservation/serialization. For large media imports, use streaming writes; do not buffer the entire file in memory.

Do not simply create a placeholder final file then write into it. If the process dies, that placeholder can be mistaken for a completed zero-byte asset. Prefer a distinct reservation sidecar and a staging file.

### Project index consistency

The media file and `imported.txt` currently form two separate writes. A media file can commit while index append fails, leaving an orphan; or an index append can be partial if interrupted. Better options:

- Treat the media file as authoritative and make the index a rebuildable derived index; append through a temp-file + atomic replacement under a project-level mutex.
- Or use a small transactional metadata store if project metadata is expected to grow and concurrent updates matter.

Do not silently swallow index-write failures. Emit a distinct `media_import.index_failed` event and either roll back the committed media file or mark it as committed-but-unindexed for startup repair. Choose one policy and test it.

### Startup recovery

At project open:
- identify stale staging files and reservation markers;
- never delete a valid final asset based only on age;
- verify whether a matching final file exists before removing a marker;
- clean abandoned staging files after a conservative age threshold;
- rebuild or reconcile the import index against committed media assets.

### Tests and acceptance

Inject process death / simulated crash after each state transition: reservation, first write, partial write, sync, rename, index temp write, index commit. After restart, the project must contain either the old valid state or the fully committed new asset, never a truncated final asset presented as complete.

## R4 — Preview pixel copies and 16-bit precision

### Recommended design

Separate two distinct goals:

- **Reduce copies/allocations for the existing SDR preview.**
- **Preserve HDR/high-bit-depth information where the product actually needs it.**

For the current 8-bit SDR UI, keep the three reusable Bitmap buffers and measure the copy cost. Reuse a direct/native byte buffer only if the JNI/UniFFI API can safely expose a stable lifetime; a direct buffer by itself does not eliminate the copy into a software Bitmap.

For HDR/high-bit-depth preview, do not silently reinterpret a high byte as a complete 8-bit pipeline and call it HDR. Either:
- explicitly tone-map/convert to SDR in the native render pipeline before crossing the bridge; or
- add a separate RGBA_F16 / hardware-buffer preview path with explicit color-space metadata and a tested fallback.

A Surface/AHardwareBuffer path can remove CPU pixel copies, but it changes ownership, synchronization, lifecycle and color-format semantics. It should be a separately gated backend, not a small patch to `intoBitmap`.

### Recommended sequence

1. Instrument native render time, JNI transfer time, Bitmap copy time, UI upload/draw time separately.
2. Compare current 3-buffer Bitmap path with an RGBA_F16 path only on HDR devices/content.
3. Prototype Surface/AHardwareBuffer interop on a small supported device matrix.
4. Retain Bitmap fallback for unsupported devices and all error paths.

### Tests and acceptance

- SDR pixel parity within defined tolerance.
- HDR color bars / PQ / HLG test vectors with color-space validation.
- portrait/landscape, stride, row alignment and buffer lifetime stress.
- rapid seek while old frame buffers are still in use.
- memory pressure and Activity recreation.
- no use-after-free or GPU fence wait on the UI thread.
- report actual CPU copy bytes/frame and P95 copy duration.

## R5 — Coordinated CPU/GPU/decoder/export memory budget

### Recommended design

Replace independent static cache ceilings with a shared native memory-budget coordinator. The coordinator should track *accounted allocations* by owner:

- decoded source frames;
- treated/composited frames;
- GPU texture pool;
- GPU readback ring;
- decoder working sets / FFmpeg buffers where measurable;
- export encoder queue and in-flight frame payloads;
- Android Bitmap preview buffers;
- thumbnails/waveforms and AI model caches.

Every pool reports current bytes, peak bytes, allocation count and eviction count. Use conservative estimates for third-party decoder allocations and label them estimated, not exact.

The coordinator should expose a budget snapshot and a pressure level. Allocation policy should prioritize the active playback working set over speculative thumbnails/prefetch and over discardable caches. Under pressure:
1. stop or reduce speculative prefetch;
2. evict cold source/treated frames;
3. reduce thumbnail cache;
4. reduce preview resolution / in-flight count if necessary;
5. shrink idle GPU texture pools;
6. never evict buffers still referenced by an in-flight GPU command or encoder job.

Keep hard safety caps for GPU and decoder resources; the coordinator is not permission to allocate the whole app budget to one pool.

### Budget calibration

Do not assume `memoryClass / 4` is the correct total application budget. Calibrate on low-memory and high-memory physical devices using PSS/RSS, native heap, Java heap, GPU allocation telemetry where available, peak decode concurrency and export workloads.

The Android memory-budget APIs documented for Android 17 QPR2 (API 37.2) are optional and must be runtime-gated. Aurora's minSdk is lower, so keep `onTrimMemory`, ActivityManager and existing cache controls as the compatibility path. If adopting the newer API, callbacks must be fast, lock-free, allocation-light and dispatched away from UI/render threads.

### Tests and acceptance

- long 4K timeline with many clips/effects;
- playback + thumbnail generation + waveform + export contention;
- background/foreground and `onTrimMemory` levels;
- low storage and low memory;
- integrated GPU shared-memory device;
- repeated open/close project cycles.

Acceptance: no unbounded cache growth, no eviction of in-flight resources, stable PSS after warm-up, and predictable fallback under pressure.

## R6 — Deadline-aware preview diagnostics; separate offline export throughput

### Correct interpretation

The 50 ms preview slow-event threshold can miss frames that exceed a 30 FPS interval (~33.3 ms). However, the Android playback summary already records deadline misses, so do not duplicate that counter blindly.

The 100 ms export slow-event threshold is not automatically a defect: offline export is not a real-time 30 FPS playback stream. Export should be judged by throughput, queue wait, total duration and stability, not by a playback deadline.

### Recommended design

- For playback, compute the frame budget from actual target cadence (display refresh / playback FPS), and record deadline overrun separately from decode/render duration.
- Keep event logging sampled/rate-limited; aggregate histograms or fixed-size rolling distributions and emit summaries at playback stop / interval.
- Record P50/P90/P95/P99 for request latency, decode, composite, JNI/Bitmap copy, and total frame presentation where possible.
- For export, report frames/sec, media-seconds per wall-second, encoder queue wait, GPU readback wait, encode time, dropped/retried frames, and ETA stability. Keep a slow-frame threshold only as a diagnostic heuristic, not as a pass/fail deadline.
- Correlate frame metrics with thermal status, process memory, CPU load, preview resolution and source codec.

Android Macrobenchmark `FrameTimingMetric` reports P50/P90/P95/P99 CPU frame duration and, on Android 12+, frame deadline overrun. Use it for UI journeys; instrument native engine sections separately with trace sections / Perfetto and structured event summaries.

### Tests and acceptance

- 30/60/90/120 Hz displays where available;
- 24/25/30/50/60 FPS source material;
- variable frame rate and long GOP;
- complex effects and transitions;
- thermal soak run, not only a cold 30-second run.

Acceptance: P95/P99 frame overrun and preview dropped-frame rate improve without sacrificing visual quality or causing excessive thermal throttling.

## R7 — NV12 per-frame allocation/resource churn

### Recommended design

Apply wgpu's own performance guidance: avoid creating many buffers/bind groups per frame; pool/reuse staging resources and group bindings by update frequency.

1. Keep the existing bounded readback ring and queue capacities.
2. Create a per-slot NV12 parameter uniform buffer once; update the slot's parameter range with `Queue::write_buffer`.
3. Create stable bind groups per slot or use a single parameter buffer with dynamic offsets that satisfy `min_uniform_buffer_offset_alignment`.
4. Do not overwrite a slot until its previous GPU submission has completed and the encoder consumer has released the corresponding CPU payload.
5. Replace per-frame `data.to_vec()` allocation with a bounded reusable CPU `Vec<u8>` pool sized to the NV12 output layout. Copy mapped bytes into a checked-out vector, send it to the encoder worker, and return it to the pool only after encoding has consumed it.
6. Keep map/copy/unmap order and error cleanup exactly correct. A mapped GPU buffer is CPU-owned and cannot be used by GPU commands until unmapped; do not try to hand a borrowed mapped range to another thread unless the API/lifetime contract explicitly permits it.

The CPU copy from mapped GPU memory may remain necessary. The first target should be eliminating repeated allocation, not claiming zero-copy. Profile buffer map wait, memcpy duration, allocation count, queue wait and encoder write time separately.

### Tests and acceptance

- ring wrap-around under encoder backpressure;
- delayed encoder worker;
- cancellation while slots are mapped;
- map failure/device loss;
- repeated resolution changes;
- 4K frame allocation count and peak memory;
- exact NV12 plane/stride parity with the RGBA reference.

## R8 — NV12 eligibility and transition/HDR fallback

### Recommended design

Keep fallback correctness-first. Do not force NV12 for HDR, alpha, odd dimensions, unsupported encoders or adapters.

Next step is to classify fallback reasons in diagnostics:
- unsupported encoder input format;
- software adapter policy;
- HDR/alpha;
- odd dimensions;
- transition path;
- allocation limit;
- converter initialization or runtime failure.

Then quantify how often each occurs in real projects.

For transitions, first inspect whether the transition result can be represented as the final opaque SDR compositor texture. If yes, a later design can feed that final texture into the same NV12 converter; do not add a separate transition-only converter. If the transition path needs CPU-side blending or alpha semantics, retain RGBA fallback.

For HDR, a correct color pipeline needs explicit transfer function, matrix, range, primaries and metadata handling. A simple NV12 byte conversion is not enough to preserve HDR. Keep HDR on the current verified path until colorimetry is validated.

### Tests and acceptance

- transition boundaries and overlapping clips;
- SDR Rec.709, full/limited range;
- HDR PQ/HLG and tone mapping;
- alpha and transparent overlays;
- odd/even dimensions and stride padding;
- hardware and software encoders;
- pixel/color parity and audio/video timestamp sync.

## R9 — Representative benchmark coverage

### Recommended benchmark suite

Extend Macrobenchmark beyond cold/warm launch with deterministic journeys and a checked-in small media fixture set:

1. cold start to first interactive editor frame;
2. project open to engine-ready;
3. first preview frame;
4. paused seek/scrub;
5. continuous playback at target frame rate;
6. timeline scroll/zoom with filmstrip;
7. import local file and cloud-provider file;
8. export short SDR clip, transition-heavy clip and high-resolution clip;
9. background/foreground restore;
10. long soak with thermal and memory pressure.

For each run record:
- app build SHA, Android build, device model, ABI, GPU/driver, refresh rate;
- source codec, resolution, FPS, duration, bitrate, color space;
- project complexity (clip count, effects, transitions, overlays);
- cold/warm cache state;
- charging/battery and thermal status;
- P50/P90/P95/P99, peak memory and error counts.

Use `StartupTimingMetric` for startup and `FrameTimingMetric` for UI frame timing. Add trace sections around JNI/native phases and export start/end. Macrobenchmark compilation alone is not a benchmark run: run it on physical devices or a controlled device lab. Emulator data is useful for correctness/automation but must not be presented as real device performance.

### Before/after protocol

- Same device, OS, app build mode, source fixture and project.
- At least five warm iterations after a controlled warm-up; more for noisy export measurements.
- Alternate A/B order where possible to reduce thermal/order bias.
- Capture a baseline before code change and rerun after.
- Report medians and tail percentiles with sample counts; do not report a single best run.
- Keep raw result files and traces in CI artifacts or a benchmark evidence folder.

## R10 — Research document revision accuracy

Update `docs/research/android-export-performance.md` to identify the exact commit it describes, or mark it as a historical snapshot and link to the current audit. Every research report should include:
- exact HEAD SHA;
- date and toolchain;
- source files examined;
- commands/tests actually run;
- successful/failed/cancelled/not-run status;
- hardware details for measurements;
- measured values separated from theoretical calculations.

Do not rewrite historical measurements as if they were taken on the current code.

## Surface-based Android encoder path — separate exploratory track

Android `MediaCodec.createInputSurface()` can provide an encoder input Surface, but it must be rendered using a hardware-accelerated API. This is not a drop-in replacement for Aurora's current wgpu readback + encoder buffer path.

A prototype would need to validate:
- whether the wgpu Android backend can render/import/export the required Android Surface/HardwareBuffer on supported devices;
- EGL/Vulkan interop and explicit synchronization/fences;
- color format, dataspace, HDR metadata and presentation timestamps;
- codec capabilities and vendor-specific behavior;
- Surface lifecycle, cancellation, EOS and codec errors;
- fallback to current NV12/RGBA buffer input.

Build it behind a runtime capability gate and compare end-to-end export time, power, thermal state, memory and visual parity. Only adopt if it beats the existing path on a representative device matrix.

## External technical references

1. AndroidX AtomicFile: https://developer.android.com/reference/androidx/core/util/AtomicFile.html
   - Atomic staging write, sync and commit; no locking guarantee.
2. Kotlin coroutine cancellation: https://github.com/Kotlin/kotlinx.coroutines/blob/master/docs/topics/coroutines-cancellation.md
   - Cancellation is cooperative; blocking code may need interruption or explicit resource closure.
3. `runInterruptible`: https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines/run-interruptible.html
   - Interrupts the blocking block when cancellation occurs; depends on underlying operation responding to interruption.
4. Android coroutine best practices: https://developer.android.com/kotlin/coroutines/coroutines-best-practices
   - Explicit cancellation checks around blocking operations.
5. Android Macrobenchmark metrics: https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics
   - Startup and frame metrics; P50/P90/P95/P99; frame overrun.
6. Android memory budgets: https://developer.android.com/topic/performance/memory/app-memory-budgets
   - Memory budget declaration and runtime APIs; MemoryBudgetManager is available from Android 17 QPR2/API 37.2, so gate it on devices that support it.
7. Android thermal status: https://developer.android.com/reference/android/os/PowerManager
   - Thermal status query and listener.
8. Android MediaCodec input Surface: https://developer.android.com/reference/android/media/MediaCodec#createInputSurface()
   - Encoder Surface input and hardware-accelerated rendering requirement.
9. wgpu 30 best practices: https://wgpu.rs/doc/wgpu/documentation/best_practices/dos_and_donts/index.html
   - Avoid creating many resources per frame; reuse staging resources; group bindings by change frequency.
10. wgpu 30 Buffer mapping: https://wgpu.rs/doc/wgpu/api/buffer/struct.Buffer.html
    - Mapping callback/poll requirements and exclusive CPU/GPU ownership while mapped.

## Implementation progress — 2026-12-07

- Latest source snapshot at the time of this update: `03b2a7d240e8dacbfb965bd948958037c65f055e` (main; source snapshot includes stale-import recovery and its JVM tests).
- All changes were committed directly to `main`; no feature branch was created.
- This is a partial remediation pass. The statuses below distinguish implemented code from remaining device validation and unfinished architecture work.

| Finding | Implemented in this pass | Remaining / not yet proven |
|---|---|---|
| R1 CI | Added a fast `Verify` workflow for Rust core and GPU memory-policy tests. Expanded release host dependencies with FFmpeg development packages. Added Android release unit-test task to packaging workflow. | Branch protection remains disabled to preserve direct-main workflow. Latest release run with dependency fix is queued; Android compile/unit tests are not yet confirmed. |
| R2 import cancellation | Added provider `CancellationSignal` descriptor open where supported, cancellation callback stream close, interruptible open fallback, bounded two-import dispatcher, independent stall heartbeat and phase/byte telemetry. | Real third-party/cloud ContentProvider cancellation behavior and concurrent-device import tests remain unverified. A provider that ignores cancellation/close can still remain blocked; heartbeat exposes it. |
| R3 crash-safe commit | Replaced direct final-path writes with AndroidX `AtomicFile` staging, same-directory sidecar reservation, file sync before commit, atomic index append, and batch index rollback. Added reservation/name-safety, atomic project-index rollback and stale committed-marker recovery JVM unit tests. | Stale reservation metadata now carries the source URI; after a 24-hour stale threshold, a later import repairs the derived project index for a committed file. Full project-open recovery without a subsequent import and process-death fault-injection tests remain outstanding. |
| R4 preview copies / precision | Added bounded preview timing samples and P50/P95/P99 summaries for engine request, Bitmap copy, render total, display interval and frame-clock interval. | No zero-copy Surface/AHardwareBuffer path or RGBA_F16 HDR path was introduced. JNI transfer is not yet isolated from native request time; no physical-device before/after measurement exists. |
| R5 memory | GPU texture-pool ceiling now also derives from `AURORA_APP_MEMORY_LIMIT_BYTES` (one-eighth of app memory class, clamped to 16–64 MiB). Added deterministic policy tests. Existing CPU frame cache remains bounded by one-quarter app memory class. | This is coordinated by a common process memory-class ceiling, not yet a live shared allocator accounting every decoder, Bitmap, GPU and encoder allocation. PSS/RSS/GPU measurements and low-memory device calibration remain outstanding. |
| R6 diagnostics | Added bounded P50/P95/P99 preview timing summaries and separated display-vsync deadline from content-frame cadence using the device refresh rate. Export's 100 ms heuristic remains separate. | Needs 30/60/90/120 Hz physical-device validation and Perfetto correlation. No measured P95/P99 improvement is claimed. |
| R7 NV12 | NV12 converter now reuses its parameter uniform buffer and updates it with `Queue::write_buffer` instead of allocating a parameter buffer and temporary byte vector each frame. | Per-frame bind-group creation and mapped-readback `data.to_vec()` allocation/copy remain. A bounded CPU Vec return-to-pool design is not implemented; no allocation-count benchmark is claimed. |
| R8 fallback | Added rate-limited structured NV12 fallback reason events for disabled adapter/resolution, odd dimensions, HDR, alpha, compute adapter, device limits and conversion failure. | Need transition/HDR/encoder matrix validation and fallback-frequency telemetry from real projects. |
| R9 benchmark | Cold and warm startup Macrobenchmarks now include `FrameTimingMetric`. | Open-project, engine-ready, scrub, playback, import and export journeys are not yet implemented or run on physical devices. |
| R10 evidence | This report now records the exact implementation snapshot and distinguishes test status from proposed work. | Keep updating exact SHA, workflow run IDs, device/toolchain and raw benchmark artifacts after each implementation batch. |

### Validation evidence available at this update

- `Verify` run **47816269650** on `8f1c3c8355146bd514475a7beb908529321d9cbe`: completed successfully. The core regression test and Android-aware GPU memory-policy test both passed.
- `Verify` run **47816558603** on `62f33c246306b6a189f673479fbaa2633a7295a2`: completed successfully with the same two test groups.
- `Verify` run **47817157478** on `0c34fc1f5f3ec4b4ad85828ce8c518cbd423ca14`: completed successfully; both Rust core and GPU memory-policy test steps passed.
- `Verify` run **47817416024** on `03b2a7d240e8dacbfb965bd948958037c65f055e`: completed successfully; both Rust core and GPU memory-policy test steps passed.
- `Release` run **47815796305** on `1a80c908...`: failed before export tests completed because the Ubuntu host lacked the FFmpeg `libavutil` development package. This identified a CI environment defect, not a source regression.
- The release workflow was amended to install FFmpeg development packages and to run `:app:testReleaseUnitTest` before packaging. The latest source SHA `03b2a7d2...` has Verify and Release runs queued behind an earlier Release run; the latest Rust verification SHA `03b2a7d2...` is green, but Android unit-test and APK results are not yet available.
- No physical Android Macrobenchmark run has been performed. No speedup, lower P95, or battery improvement is claimed.
- No source-level R4 Surface/HDR path or R5 global live allocation coordinator is considered complete.

## Implementation gate

No remediation is complete until:
- code review confirms all failure and fallback paths;
- unit/integration tests pass on the exact commit;
- CI run is successful and retained;
- Android device tests cover the relevant providers/codecs/GPUs;
- before/after metrics are available for performance changes;
- logs are privacy-safe and bounded;
- rollback/fallback remains functional.

Research status: remediation designs completed; selected CI, import, memory-policy, diagnostics and NV12 resource changes implemented on main; release verification and physical-device validation still pending.


## Additional source and CI findings — 2026-12-07

The follow-up review found and fixed four additional issues after the initial R1–R10 pass.

| Finding | Root cause | Change on main | Validation / remaining |
|---|---|---|---|
| R11 — bounded caption import | `importCaptions` called `readBytes()` before enforcing the existing 4 MiB limit, allowing an oversized provider stream to allocate without bound. | Added `Media.readBoundedBytes`; rejects the first byte beyond the limit. Added exact-limit and oversized-stream tests. | Android JVM tests are included in the Release Gradle task, but have not yet completed on the latest commit. |
| R12 — Fit/Fill no-op | `fillAll` sent scale 1.0 for both `fill=true` and `fill=false`. | Uses the engine's `frameClip` command with `fill` or `fit`; applies at the clip's first frame so later keys remain intact. | Android compilation/Gradle validation is pending; the existing Rust framing implementation is reused. |
| R13 — caption I/O on engine lane | ContentResolver stream reading ran inside the serialized native-engine dispatcher. | Moved bounded provider reads to `Threads.mediaIo`; only `s.importCaptions` runs on `Threads.commands`. | Android compilation/Gradle validation is pending. |
| R14 — Release host FFmpeg mismatch | Ubuntu 24.04 supplies FFmpeg 6.1, while `concat-media` requires FFmpeg 7+ APIs (`av_frame_side_data_new`, `AVCodecContext.decoded_side_data`, `nb_decoded_side_data`). | Release APK job now uses supported `ubuntu-26.04` and asserts minimum `libavcodec 61.2.100` / `libavutil 59.3.100` with pkg-config before compiling. | New Release run is queued; successful APK build and signature/16 KB checks are not yet confirmed. |

### Follow-up commits on main

- `89df9691e77c69e7fab7a4441897a5cb7761f6fe` — bounded caption reader.
- `e3ec0659236ee52af0d73247804b32c74255e9da` — stream-time 4 MiB enforcement in caption import.
- `51b362fe9ae0c9b534e96ffadbd50c33f4c7f514` — bounded-reader regression tests.
- `2033a56c2def73db4effec7fe692727c9857f334` — real Fit/Fill framing command.
- `344d68b45fc5653a9b9df16bf386553bccaa7337` — move caption provider I/O off the engine dispatcher.
- `6dee89567aba51c4fb409080e7dad7fd1bad9350` — FFmpeg-compatible Release runner and version gate.

### CI evidence at the time of this update

- Verify run **47875708173** succeeded on `89df9691...`.
- Verify run **47875767010** succeeded on `51b362fe...`.
- Verify run **47876209435** succeeded on `2033a56c...`.
- Verify run **47876692166** for `344d68b...` is still running; the Verify workflow covers Rust core and GPU memory-policy tests, not Android JVM tests.
- Release run **47875708144** failed during native compilation because the Ubuntu 24.04 FFmpeg 6.1 headers do not provide the FFmpeg 7+ APIs used by `concat-media`. The failing symbols and fields were confirmed in the compiler output.
- Release run **47876209425** is still running on the old Ubuntu 24.04 runner; its result does not validate the runner fix.
- Release run **47876858884** for `6dee8956...` is queued and is the relevant validation of the Ubuntu 26.04 / FFmpeg 8 host fix.

No Android physical-device test or Macrobenchmark result is claimed. The outstanding R2 provider cancellation matrix, R3 process-death recovery, R4 zero-copy/HDR path, R5 global live allocation accounting, R6 refresh-rate/Perfetto validation, R7 remaining NV12 allocation reduction, R8 real-world fallback matrix and R9 editor/export journey benchmarks remain open as described above.

## Follow-up implementation and CI evidence — 2026-12-08

Source snapshot reviewed before this report update: `fdf8cd5c456a221be2cf24b84d1e491667322f65` (`main`).

### Changes committed directly to main

- `8203000454d7d6d916dfc43c570e1a699f8f918d` — changed `.github/workflows/verify-export.yml` to `cancel-in-progress: false`. Export/GPU regression evidence is no longer cancelled when a newer commit arrives.
- `21b3dfc8aa8f4424891eb83b28929312f928e1e6` — rate-limited repeated `media_import.stall` events to one per 30 seconds after the first stall; made AtomicFile staging cleanup run from `finally`; retained a committed-but-unindexed reservation marker so a later recovery can repair the derived project index; prevented post-index diagnostic failures from deleting an already indexed media file.
- `143bedb80191fbf712a31bb682bb92e20057b6b6` — clarified the import transaction completion flag.
- `fdf8cd5c456a221be2cf24b84d1e491667322f65` — moved active input/output stream references to `AtomicReference` so the cancellation callback observes the current streams across threads; staging output is atomically detached before failure cleanup.
- `bf38244829ee9e5ff77f2add9f5838d9495f925b` — changed `.github/workflows/verify.yml` to `cancel-in-progress: false`, preventing a newer push from cancelling an in-flight core regression run.

### CI observations

- Two older `Verify Export Engine` runs, **47899995477** and **47900580567**, remain `queued`; the Actions jobs endpoint returns no jobs for either run. Therefore there is no runner log or test failure to diagnose for those two attempts.
- The new verification workflow runs are being created and assigned jobs. Run **47910271660** (commit `143bedb...`) passed the dependency-free core test; the Android-aware GPU memory-policy test was still in progress at the time of this snapshot.
- Export run **47910000864** (commit `82030004...`) had started its Ubuntu 26.04 runner and was still installing FFmpeg/GPU host dependencies; Rust and export tests had not yet run.
- Runs **47910384578** and **47910384804** for `fdf8cd5...` were pending behind active runs at the time of this snapshot.
- The workflow's Ubuntu 26.04 label is valid and supported; changing it to Ubuntu 24.04 would reintroduce the known FFmpeg 6.1 versus FFmpeg 7+ API mismatch. The old queued runs have no job objects, so their wait is before test execution; no repository code change can repair a GitHub-hosted runner that has not been assigned.
- `Verify` and `Verify Export Engine` now both preserve in-flight test evidence with `cancel-in-progress: false`. GitHub concurrency still permits only one pending run per group, so a newer pending run can replace an older pending run; it does not cancel the currently running job.

### Remaining validation limits

- These changes are committed to `main`, but the Kotlin/Android JVM suite has not yet been run on `fdf8cd5...`. The Release workflow runs `:app:testReleaseUnitTest` as part of APK packaging and requires the native toolchain/runtime setup; it is tag/manual, not an automatic per-push check.
- No physical Android provider cancellation matrix, process-death fault injection, Surface/AHardwareBuffer preview, global live memory coordinator, full export fallback matrix, or editor/export Macrobenchmark has been executed.
- Do not mark the affected R1–R9 items complete until the exact current SHA has green CI and the relevant Android device/benchmark evidence exists.

## Follow-up source and workflow correction — 2026-12-08 (continued)

### Additional import regression

- `7ffb9e6da9068c691977630051810dc5ae2de2e0` — media copy now uses a bounded-progress read helper. If a non-empty provider read returns zero, it falls back to a single-byte read rather than spinning in a CPU loop.
- `203c8fa132d0a08d4fe584e9a3dca2944f290bd2` — added `zeroProgressProviderReadFallsBackToOneByteInsteadOfSpinning`, covering the zero-progress case, a valid zero-valued byte, normal subsequent reads and EOF.

### Additional CI defect found from a real job log

The `Verify` workflow's `Record verification identity` step wrapped shell variables and command substitutions in unescaped Markdown backticks. Bash treated those backticks as command substitution, attempted to execute the commit SHA, runner names, and result string as commands, and produced errors such as `command not found`. The step misleadingly still returned success because the final `echo` succeeded. The actual run log exposed this.

- `523c9dd51124f42e97ffc990c4115e790b6dfe4d` — replaced the broken `echo` lines with one `printf` call; values are now interpolated as data and no Markdown backticks are sent to the shell.

### CI evidence update

- Verify run **47910271660** on `143bedb...` completed successfully. The dependency-free core tests, Android-aware GPU memory-policy tests and project model/edit tests all passed; the project suite reported **191 passed, 0 failed**.
- That run's identity-summary step revealed the quoting defect above; the workflow fix is in `523c9dd...`, and its own Verify run **47910806001** was queued at this snapshot.
- Verify run **47910688969** and Export run **47910688933** for `203c8fa...` were pending at this snapshot; these are the runs relevant to the zero-progress helper and its test.
- Export run **47910000864** on `82030004...` was still in the host dependency installation step; the export Rust tests had not yet run.
- The two older runs **47899995477** and **47900580567** still had no job objects. They remain unresolved stale queue entries, not test failures.
- Android JVM tests for the latest Kotlin changes and all physical-device validation remain unconfirmed. No release APK success is claimed.



## Workflow retirement — 2026-12-08

At the repository owner's explicit request, the automatic verification workflows were removed from `main`:

- `.github/workflows/verify.yml` — deleted.
- `.github/workflows/verify-export.yml` — deleted.
- `.github/workflows/release.yml` — retained. Its triggers remain version tags (`v*`) and manual dispatch; its Rust regression, Android unit-test/build, GPU/export checks and APK validation steps remain unchanged.

**Operational consequence:** ordinary pushes to `main` and pull requests no longer start these two verification suites. The Release workflow is not a replacement for a per-push check because it does not run on normal branch pushes or pull requests. Historical run IDs and workflow changes recorded earlier in this document remain historical evidence, not active workflows. No source code, Rust tests, Android bridge, release packaging steps, signing configuration, or release triggers were changed in this retirement.


## Follow-up code audit — 2026-12-08 (R11–R13)

**Exact source revision:** `20a0775b763f3a7464df7caa1bb33bc00ebfcea0` (`main`).
**Scope:** additional source-level checks after the R1–R10 remediation plan. These findings are additions; they do not change the historical R1–R10 evidence above.

### R11 — ContentResolver fallback does not receive the cancellation signal

**Observed implementation:** `Media.openCancellableInput` first calls `ContentResolver.openAssetFileDescriptor(uri, "r", signal)`, then falls back to `ContentResolver.openInputStream(uri)` when the descriptor path is unsupported or returns null. The latter API has no `CancellationSignal` parameter. Closing the acquired stream from the coroutine cancellation callback is useful best-effort cleanup, but it cannot cancel an open call before the stream reference exists and cannot force a non-cooperative provider to stop.

**Recommended solution:**
1. Keep `openAssetFileDescriptor(uri, "r", signal)` as the preferred path. Android documents the cancellation-signal overload and notes the descriptor can be a pipe; it must be closed by the caller.
2. Evaluate `openFileDescriptor(uri, "r", signal)` only as a fallback for providers that expose a full file. It does not support providers that return sub-sections; retain the asset-descriptor path for those providers.
3. For providers that require `openInputStream`, explicitly label cancellation as best-effort. Install the close callback immediately after acquisition, make acquisition/read stall duration observable, bound import concurrency, and prevent publication of partial files. Do not claim a guaranteed timeout if the provider ignores cancellation/close.
4. Use `runInterruptible` only as an additional measure for interruptible JVM operations; Kotlin documents cancellation as cooperative and interruption only affects blocking calls that respond to thread interruption.
5. Avoid broad exception fallback: do not turn permission denial, not-found, provider I/O or cancellation errors into an alternate open attempt. Fallback only for the specific unsupported capability/null result that is understood.

**Regression matrix:** asset descriptor success; descriptor null; unsupported descriptor; full-file descriptor fallback; sliced asset; cancellation during open; cancellation during blocked read; provider ignores interrupt; stream close race; two imports with one stalled; no partial final file/index on every failure.

### R12 — Reservation recovery waits 24 hours despite a 5-second heartbeat

**Observed implementation:** `Media` refreshes reservation marker modification time every 5 seconds, while `STALE_RESERVATION_MS` is 24 hours. `imported(projectPath)` calls recovery when project import metadata is read, but the marker is still considered live until that 24-hour age threshold passes. A process death can therefore leave an interrupted reservation or committed-but-unindexed repair marker for up to a day.

**Recommended solution:**
- Derive a conservative stale lease from the heartbeat interval rather than using a 24-hour fixed delay. An initial 60-second lease is a testable starting point, not a production constant until Android filesystem timestamp precision, long provider stalls and device behavior are validated.
- Keep heartbeat independent of the blocked read so a genuinely active stalled import continues refreshing its reservation.
- Persist a transaction state/token sufficient to distinguish an in-progress staging file from a media file already committed but not indexed.
- Recovery rules: committed final file + matching marker => repair the derived index idempotently, then remove marker; no committed final file + stale marker => remove abandoned marker/staging file; never delete a valid final asset solely because its timestamp is old.
- Make recovery idempotent under concurrent project reads/imports using the existing project-level serialization (or a narrowly scoped lock); do not assume AndroidX `AtomicFile` provides inter-thread/process locking.
- Add fault-injection tests at reservation, first/partial write, sync, AtomicFile finish, index write/commit and marker deletion, plus lease boundary and concurrent recovery tests.

### R13 — Oversized FrameCache replacement can leave an obsolete cached frame

**Observed implementation:** `FrameCache::insert` computes the incoming frame byte size and returns immediately when it exceeds `self.budget`. This happens before the map entry for the same key is removed. If that key already has a cached frame, `get(key)` can subsequently return the old frame even though the caller just replaced it with an oversized new frame. The old bytes also remain counted in `held`.

**Recommended solution:**
- Remove any existing entry for the key first and subtract its pixel bytes from `held`.
- If the new frame exceeds the budget, return without inserting it. Preserve the documented behavior that an oversized frame is used by the caller but not cached; do not evict unrelated entries.
- For normal-sized frames, insert/update and perform the existing LRU eviction until `held <= budget`.
- Use checked accounting or debug assertions so `held` always equals the sum of cached pixel-buffer lengths.
- Add tests for oversized replacement (old key absent, exact held/len), same-key normal replacement, zero-byte/zero-budget behavior, and LRU eviction after replacement.

### External technical references reviewed

- Android `ContentResolver` cancellation-aware asset/file descriptor APIs: https://developer.android.com/reference/android/content/ContentResolver
- AndroidX `AtomicFile` transaction semantics and explicit lack of locking: https://developer.android.com/reference/androidx/core/util/AtomicFile
- Kotlin coroutine cancellation and `runInterruptible` limits: https://kotlinlang.org/docs/cancellation-and-timeouts.html and https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines/run-interruptible.html
- Android Macrobenchmark frame timing percentiles and deadline overrun: https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics
- Android app memory budget pressure levels (optional, API 37.2+; runtime-gate and preserve legacy trim path): https://developer.android.com/topic/performance/memory/app-memory-budgets
- wgpu resource reuse guidance: https://wgpu.rs/doc/wgpu/documentation/best_practices/dos_and_donts/index.html
- Android `MediaCodec.createInputSurface()` requirements for a separate hardware-rendered encoder path: https://developer.android.com/reference/android/media/MediaCodec#createInputSurface()

### Audit status

These are source-level findings and researched designs, not implemented fixes. No performance improvement, provider cancellation guarantee, physical-device behavior or CI pass is claimed. Track implementation and exact-SHA validation in the modular architecture roadmap.


### Current CI policy (owner decision, 2026-12-08)

One consolidated `Verify` workflow is explicitly authorized for source changes. Do not create a separate overlapping export workflow. Keep Release tag/manual packaging behavior unchanged; use one exact-SHA push-triggered verification run, inspect it to completion, and do not dispatch duplicates.


## CI failure investigation — FFmpeg 8.0 BT.2020 matrix spelling (2026-12-08)

The consolidated verification workflow exposed two HDR decode failures in `concat-media`: the normal HDR-to-BT.709 path and the deep HDR GPU-preserving path both failed while validating the filter graph with `Invalid argument`. The generated `scale` options used `in_color_matrix=bt2020nc` for BT.2020 non-constant-luminance input (and the deep path used the same spelling). The FFmpeg 8.0.1 `scale` filter option table lists the accepted matrix value as `bt2020`; the exact tagged `n8.0.1` `vf_scale.c` option table likewise exposes `bt2020` and not `bt2020nc`. Later FFmpeg source adds `bt2020nc` as an alias. This is a version-compatibility defect in the generated filter string, not a missing package and not the `intent=perceptual` option (which is a libswscale option).

**Fix:** emit `bt2020` for BT.2020 NCL in both `ColorSignal::bt709_args` and `ColorSignal::native_args`. Preserve `bt2020c` for constant-luminance metadata rather than silently mislabelling it as NCL; this value requires a separate capability/compatibility path and must not be represented as equivalent. Add direct assertions for both ordinary and deep filter strings and keep the two file-backed HDR tests as runtime regression coverage.

References:
- FFmpeg 8.0.3 scale filter accepted matrix values: https://ayosec.github.io/ffmpeg-filters-docs/8.0/Filters/Video/scale.html
- FFmpeg 8.0.3 tagged scale filter source: https://github.com/FFmpeg/FFmpeg/blob/n8.0.1/libavfilter/vf_scale.c
- Later FFmpeg scale option table includes the `bt2020nc` alias: https://ffmpeg.org/doxygen/8.1/vf__scale_8c_source.html

This is a source-level diagnosis and patch proposal until the exact-SHA Actions run passes. Do not mark the HDR issue complete before the HDR runtime tests and the full consolidated verification workflow finish successfully.


### Exact CI package confirmation

The failed GitHub Actions log identifies the installed packages as Ubuntu Resolute `7:8.0.1-3ubuntu2`, including `libavfilter11`. The exact FFmpeg `n8.0.1` source option table for `libavfilter/vf_scale.c` contains the `bt2020` matrix option and does not contain `bt2020nc`. This confirms the compatibility diagnosis against the actual CI package version rather than extrapolating from a later 8.0 patch release.
