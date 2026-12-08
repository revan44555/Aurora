# Aurora modular architecture roadmap

**Status:** first modularization pass landed; Verify CI passed historically on `920087f`. The `Verify` and `Verify Export Engine` workflows were subsequently removed from `main` on 2026-12-08 by repository-owner request. Only the tag/manual `Release` workflow remains; it is not an automatic per-push or pull-request CI gate. Follow-up modularization is in progress.
**Baseline:** `5146d53ef36395d7cef086a661653d016e130647` on `main`.
**Constraint:** preserve document compatibility, public crate APIs, playback/render/export behavior, and current performance characteristics unless a separately measured change is justified.

## Architectural rules

1. Split by cohesive responsibility and dependency direction, not by line count.
2. Keep stable public facades (`lib.rs` and existing public module paths) while moving implementation into focused private submodules.
3. Keep the dependency direction explicit: document/core types -> project operations -> media/render services -> host orchestration -> Android bridge/UI. Lower layers must not depend on higher layers.
4. Do not introduce generic frameworks or abstractions without at least two real consumers.
5. Preserve serialized field names, defaults, tolerant parsing, unknown-field round trips, and undo/redo semantics.
6. Add or move regression tests in the same change as each extraction.
7. Establish baseline measurements before changing hot paths. Refactors must not be described as performance improvements without measurements.
8. Avoid large cross-layer changes in one step. Each extraction must have a clear boundary, API, tests, and rollback point within the consolidated delivery.

## Inventory and target files

### 1. Project model and edit domain — first priority

- `src/crates/concat-project/src/lib.rs`: keep crate exports minimal; regression tests now live in `tests.rs`.
- `src/crates/concat-project/src/model.rs`: keep as a compatibility facade and split the document model by domain:
  - `model/clip.rs`: clip kinds, fields, keyframes, transforms, effects, and clip-local normalization. `model::Clip` and `model::ClipKind` remain public through re-exports.
  - `model/timeline.rs`: timeline lanes, clip lookup, background ownership, and duration.
  - `model/media.rs`: media-bin items, audio streams, media kind/origin, and colour-range metadata.
  - `model/settings.rs`: video settings, colour-space and canvas serialization.
  - `model/project.rs`: project root, custom fonts, and missing-media queries.
- `src/crates/concat-project/src/commands/mod.rs`: retain command parsing/dispatch and shared invariants; move command-family implementation into focused submodules. Existing `clips.rs`, `audio.rs`, `media.rs`, `properties.rs`, `timelines.rs`, and `tracks.rs` are the starting boundaries, not a reason to duplicate logic.
- `src/crates/concat-project/src/commands/clips.rs`: inspect and split only where cohesive groups emerge (time edits, placement/ordering, clip content/effects). Keep atomic edit and undo behavior.
- `src/crates/concat-project/src/editor.rs`: separate history storage/coalescing from command application only if the ownership boundary can be made explicit without changing snapshot semantics.
- `src/crates/concat-project/src/doc.rs`: isolate wire-format migration/validation from serialization mechanics if current call graph supports it.

### 2. Media pipeline

- `src/crates/concat-media/src/encode.rs`: encoder orchestration and frame submission/drain lifecycle. Initial extraction now places codec choices/options in `encode/codec.rs` and JPEG thumbnail output in `encode/jpeg.rs`; next isolate backend selection and the encoder state machine. Preserve hardware fallback, stall detection, NV12 acceptance, HDR metadata, and alpha rules.
- `src/crates/concat-media/src/decode.rs`: decoder lifecycle, seeking, and frame conversion/filter graph. Initial extraction now places public decoder options, colour-range and colour-signal policy in `decode/options.rs`, preserving the existing `decode::DecodeOptions`, `ColorRange`, and `ColorSignal` API paths. Preserve seek landing and hardware-to-software fallback.
- `src/crates/concat-media/src/pool.rs`: reader lifecycle/LRU, still-frame retention, and aggregate stats. The generic byte-budgeted frame cache lives in `pool/cache.rs`; per-file decoder state and probed media facts now live in `pool/reader.rs`. Both remain behind the existing `pool` API. Introduce a single memory-accounting contract only after mapping every owner and shared `Arc` lifetime.
- `prefetch.rs`, `feed.rs`, `scrub.rs`, and `samples.rs`: clarify scheduling, prefetch ownership, and scrub-specific policy; avoid creating another cache layer.

### 3. Render and export

- `src/crates/concat-render/src/gpu.rs`: inspect production code separately from embedded tests and shader/pipeline setup. Split device/resource lifecycle, render pass execution, readback, and export-facing frame submission only where ownership is real. Keep GPU resource limits and device-loss fallback intact.
- `src/crates/concat-export/src/lib.rs`: retain the public export facade; preview planning/source preparation now lives in `preview.rs` behind root re-exports. Next separate export orchestration, timeline resolution, frame scheduling/readback, audio muxing, and encoder handoff. Preserve bounded in-flight frames and backpressure.
- `src/crates/concat-effects/src/shader.rs`: manifest/host binding contract, validation/budget checks, and transition shader compilation. The WGSL source library is isolated in `shader/source.rs`; preserve generated shader strings and binding contracts with tests.
- `src/crates/concat-text/src/lib.rs`: font discovery/fallback, layout/wrapping, glyph rasterization, decoration painting, and canvas composition. Shape figure types and shape rasterization now live in `shapes.rs`, re-exported through the existing crate API. Keep RTL, emoji, and multilingual output covered while splitting remaining font/layout responsibilities.

### 4. Host orchestration and Android boundary

- `src/crates/concat-host/src/playback.rs`: playback clock/control, worker supervision, and stream callback orchestration. Initial extraction now puts request/spec conversion in `playback/spec.rs` and the memory-mapped WAV PCM reader in `playback/pcm.rs`; next isolate cache/worker and mixing responsibilities. Preserve real-time thread constraints and bounded queues.
- `src/crates/capcraft-android/src/session.rs`: split session lifecycle/state, project editing operations, timeline view projection, media import/export helpers, and frame/preview bridge. Keep JNI-facing signatures stable.
- `.../ui/editor/EditorViewModel.kt`: separate editor state/reducer, command dispatch, import/export coordination, and screen-facing projections.
- `.../ui/editor/panels/PanelHost.kt`: separate panel routing/state ownership from shared panel composition.
- `.../ui/editor/panels/TextPanels.kt`: split text editing, style controls, typography, and caption-specific panels while retaining shared reusable controls.
- `.../ui/editor/Timeline.kt`, `EditorScreen.kt`, and `Dock.kt`: inspect for state ownership and UI composition boundaries; do not split composables merely to reduce file size.

## Delivery sequence

- [x] Inventory actual production-code and test boundaries; identify the first safe extraction.
- [x] Extract the project crate regression suite from `lib.rs` into `tests.rs`.
- [x] Extract the clip model into `model/clip.rs`, preserving `model::Clip`.
- [x] (Historical; the Verify workflow was removed from `main` on 2026-12-08.) Add the project crate regression suite to Verify CI.
- [x] Complete the first project model boundaries: clip, timeline, media, settings, and project facade; next inspect command boundaries.
- [x] Move media decode/encode/cache regression suites into dedicated test modules; preserve test visibility and parent-module access.
- [x] Extract the reusable byte-budgeted frame LRU into `pool/cache.rs` without changing the `pool::FrameCache` API.
- [x] Isolate per-file decoder state and media facts in `pool/reader.rs` behind the existing `ReaderPool` API.
- [ ] Refactor media cache/reader ownership and add memory-pressure tests/telemetry.
  - [x] Make `ReaderPool::clear()` release held in-memory still frames; add a `Weak<Frame>` regression test.
  - [x] Bound held-still pixel buffers by a dedicated byte budget as well as the 24-entry cap; expose still and combined managed-byte counters and test byte eviction, replacement accounting, and the single-oversized-frame exception.
  - [x] Remove the low-memory Android cache floor and size normal frame/still retention as one combined allowance (frame cache receives 8/9; retained stills receive 1/9; the documented single-oversized-still exception remains).
  - [x] Separate memory-pressure trimming from project teardown: release decoded frames/readers/stills while preserving media facts and proxy/scrub mappings; add a regression test.
  - [x] Feed `ActivityManager.getMemoryClass()` into the Rust host before scheduler creation; `CapCraftApplication` sets `AURORA_APP_MEMORY_LIMIT_BYTES` before `init()`, and both the CPU frame cache and GPU texture pool read that process limit.
  - [x] Wire Android `onTrimMemory()` at `RUNNING_LOW` and stronger levels into the native `trim_memory()` hook; log available memory, Java heap and native heap before trimming reclaimable preview state.
  - [ ] Add pressure-level-aware future budget reduction; the current bridge intentionally performs a full preview-cache trim and does not yet change cache budgets by trim level.
  - [x] Add deterministic Rust tests for Android-aware GPU texture budget caps and existing frame-cache budget policy.
  - [ ] Confirm green CI on the exact current main SHA and run trim/mapping behavior on low-memory physical Android devices.
- [x] Move playback, shader, text, and export regression suites into dedicated test modules.
- [x] Separate encoder codec/options and JPEG responsibilities behind the existing `encode::VideoCodec`, `encode::EncodeOptions`, and `encode::jpeg` API paths.
- [x] Separate decoder options and colour-signal policy behind the existing `decode::DecodeOptions`, `decode::ColorRange`, and `decode::ColorSignal` API paths.
- [ ] Refactor decode/encode/export orchestration behind stable APIs.
- [x] Extract monitor preview request, plan, source and prefetch APIs into `concat-export/src/preview.rs`, preserving crate-root exports (historical fast Verify passed; targeted export tests were pending at that snapshot).
- [x] (Historical; the workflow was removed from `main` on 2026-12-08.) Add targeted `Verify Export Engine` CI for `concat-export` and its native/GPU dependencies, including `concat-vision` path filters.
- [x] Isolate the shared WGSL source library in `shader/source.rs` while retaining the shader host contract and public API.
- [x] Isolate text shape types and shape-canvas rendering in `concat-text/src/shapes.rs` without changing the public crate API.
- [ ] Refactor render/effects/text modules with golden and contract tests.
- [x] Separate playback specs and PCM cache reading behind the existing `playback::ClipSpec`, `playback::audible`, and playback engine API paths.
- [ ] Refactor host playback and Android session/UI boundaries.
- [ ] Run the expanded Release CI crate suites, Android JVM tests, APK/ABI checks, and device journeys where hardware is available.
  - [ ] Re-run the Release workflow after the `concat-export` shared canvas helpers and hardware-encoder retry regression tests compile cleanly.
- [ ] Review the complete diff for public API, document compatibility, performance, and dependency regressions before one consolidated commit and one push.

## Validation gates

- Rust: `cargo fmt --check` where compatible with existing formatting, targeted crate tests, then full workspace tests.
- Android: JVM unit tests, release build, macrobenchmark compilation, APK signature and 16 KB alignment checks.
- Compatibility: old/new document fixtures, unknown-field round trips, serde/schema snapshots, undo/redo and gesture coalescing.
- Performance: establish before/after p50/p95/p99 for startup, project open, first preview, scrub, playback, import, and export; record CPU, native/GPU memory, frame deadline misses, and thermal state.
- Hardware: validate Vulkan/GLES, SDR/HDR, hardware/software codec fallback, variable frame rate, and low/mid/high memory devices. CI success is not a substitute for physical-device evidence.


## Follow-up code-audit remediation backlog — 2026-12-08

**Audit baseline:** `20a0775b763f3a7464df7caa1bb33bc00ebfcea0` (`main`).
**Research:** [`docs/research/aurora-remediation-research-2026-12-07.md`](../research/aurora-remediation-research-2026-12-07.md), including the R1–R10 design and the R11–R13 follow-up findings below.
**Rule:** these are planned tasks, not completed work. Do not tick an item until its regression tests pass and the evidence is attached to the exact resulting main SHA. Do not create a branch for this work; preserve the existing direct-to-`main` delivery convention.

### Priority 0 — correctness and import integrity

- [ ] **R11 — Make ContentResolver fallback cancellation behavior explicit and bounded.** In `Media.openCancellableInput`, keep the `openAssetFileDescriptor(uri, "r", cancellationSignal)` path as the preferred path. The `openInputStream(uri)` fallback has no cancellation-signal parameter; do not claim it is fully cancellable. Evaluate a cancellation-aware `openFileDescriptor(uri, "r", signal)` fallback only for providers that support full-file descriptors; retain the asset-descriptor path for sliced assets. For providers that only support `openInputStream`, register cancellation to close the acquired stream, make acquisition/read stalls observable, isolate import workers behind a small bounded concurrency limit, and report a typed timeout/failure without publishing partial media. Never promise a hard cancellation guarantee for a provider that ignores both cancellation and close. Test unsupported-operation, null descriptor, sliced asset, blocking open, blocking read, close-on-cancel, interruption-ignoring provider, and a second import progressing while one provider stalls.
- [ ] **R12 — Replace the 24-hour stale-reservation delay with a heartbeat-derived recovery lease.** The active import heartbeat refreshes the marker every 5 seconds, so a 24-hour stale threshold delays recovery unnecessarily after process death. Derive a conservative configurable lease from the heartbeat interval (initial target: 60 seconds, subject to filesystem timestamp precision and physical-device validation). Persist marker state sufficient to distinguish reserved/staging from committed-but-unindexed media. Recovery must never delete a valid committed file solely because it is old; repair the derived project index when a committed file and marker agree, and remove only abandoned staging/reservation state. Add restart/fault-injection tests around reserve, first write, sync, AtomicFile finish, index commit, and recovery at just-before/just-after lease boundaries.
- [x] ~~**R13 — Fix oversized FrameCache replacement leaving a stale entry.**~~ In `src/crates/concat-media/src/pool/cache.rs`, `insert` returns immediately when the incoming frame exceeds the entire budget, before removing an existing entry with the same key. Remove and subtract the previous same-key entry before deciding not to cache the oversized replacement. Preserve the documented one-oversized-frame caller-owned behavior (return 0, do not cache it). Add a regression test proving `get(key)` cannot return the old frame and `held()`/`len()` remain exact after oversized replacement; also test normal replacement and zero budget.

### Priority 1 — verification policy and evidence

- [ ] **R1 — Establish one consolidated, budgeted verification workflow.** The owner has now explicitly authorized a new `Verify` workflow for source changes. Keep it as one workflow run per main push, covering the relevant Rust regression suites and Android JVM/Kotlin checks in a single run; do not recreate a separate overlapping `Verify Export Engine` workflow. Preserve the existing manual/tag-triggered Release workflow unchanged. Follow the CI budget below: inspect exact-SHA runs, never dispatch a duplicate when the push-triggered run exists, wait for completion, inspect failed-step logs, and record the exact run URL and result. A skipped, queued, cancelled, or previous-SHA run is not a pass.
- [ ] Reconcile the audit and remediation document revision metadata with the exact source SHA before each new evidence snapshot; preserve older snapshots as historical rather than rewriting their claims.

### Priority 2 — measurable performance and memory

- [ ] **R9 — Expand Android Macrobenchmark journeys.** Keep cold/warm startup; add deterministic project-open/engine-ready, first-preview, timeline scrub, playback, and representative complex-timeline journeys with stable fixture projects. Report P50/P90/P95/P99 and frame-overrun data where supported. Run on physical low/mid/high-tier devices; compilation alone is not a benchmark result.
- [ ] **R5 — Add coordinated memory visibility before introducing a global budget.** First expose per-owner current/peak bytes, allocation/eviction counts and confidence (measured vs estimated) for CPU frame caches, retained stills, GPU textures/readback, decoder working sets, Android preview buffers and export in-flight payloads. Correlate with process PSS/RSS, Java/native heap and device memory class. Then implement pressure-level actions prioritizing visible playback; pause speculative prefetch and evict cold caches before touching active/in-flight resources. Keep hard per-pool caps and GPU fence/encoder ownership guarantees.
- [ ] **R6 — Make preview telemetry cadence-aware.** Retain existing Android deadline-miss counters; do not duplicate them. Add percentile summaries for frame request/decode/composite/bridge/presentation stages and correlate with target cadence/display refresh. Keep export diagnostics separate: frames/sec, media-seconds per wall-second, queue wait, readback, encode, retries and thermal stability; the 100 ms export heuristic is not a playback deadline.
- [ ] **R7 — Reduce NV12 per-frame allocation only after profiling.** Measure mapped-buffer wait, mapped-range copy, allocation count, CPU memcpy, encoder queue wait and encode time independently. If allocation churn is material, use bounded reusable CPU payload buffers and per-readback-slot uniform/bind-group resources; return payload buffers only after encoder consumption. Preserve map/copy/unmap ordering, backpressure and output parity. Do not claim zero-copy while a mapped-range ownership copy remains.
- [ ] **R8 — Instrument NV12 fallback reasons.** Count and report unsupported encoder/adapter, HDR, alpha, odd dimensions, transition, allocation-limit and runtime-conversion fallback separately. Keep correctness-first RGBA fallback. Prototype transition-to-final-opaque-SDR-texture reuse only if color/alpha semantics and parity tests prove it valid.
- [ ] **R4 — Measure preview bridge costs and precision.** Separate native render, JNI transfer, Bitmap copy and UI presentation timings. Preserve the existing Bitmap fallback. Treat RGBA_F16/Surface/AHardwareBuffer as a separately gated backend with explicit color-space, stride, fence, lifetime, device-loss and fallback tests; do not call the existing 8-bit bridge HDR or zero-copy.
- [ ] **R3 — Preserve crash-safe import transaction invariants.** Continue using same-directory AtomicFile staging, finish/fail semantics, reservation serialization and index-repair policy. Add process-death fault injection at every transaction boundary and prove that restart yields either the previous valid state or a complete committed asset, never a truncated final asset.
- [ ] **R2 — Complete import stall/cancellation and bounded scheduling tests.** Ensure heartbeat runs independently of blocked provider calls; count bytes only after successful writes; keep logs privacy-safe; bound concurrent imports; prove that cancellation/cleanup cannot race with a still-writing worker.
- [ ] **R10 — Correct stale research revision labels.** Fix the revision metadata in the affected Android export research document in a separate documentation change when its current source revision is re-audited; do not retroactively alter historical findings.

### Verification workflow policy

- `.github/workflows/verify.yml` is the single source-change validation workflow. It runs only for relevant pushes to `main` (plus an intentional manual run when no equivalent exact-SHA run exists).
- Keep the workflow scope consolidated: Rust regression suites, including `concat-media`, and Android unit/Kotlin compilation checks. Do not add a second overlapping export workflow or dispatch duplicate runs.
- The Release workflow remains reserved for release packaging/signing and tag releases; do not run it as a routine substitute for source verification.

### Acceptance and completion discipline

- Each code change includes a focused regression test in the same change.
- Preserve public Rust/Kotlin APIs, serialized project compatibility, playback/render/export parity and existing fallbacks.
- Run targeted Rust tests, Android JVM tests, release build and applicable APK/ABI checks for the exact candidate SHA.
- Physical-device evidence is required for provider behavior, memory pressure, Surface/HDR, thermal and performance claims; CI or compilation alone cannot satisfy those gates.
- Record baseline and after values under matched device/OS/build/project/media/power/thermal/cache conditions. Use distributions (P50/P90/P95/P99), not single best-case timings.
- Keep all work on `main`; do not open a branch. Review the complete diff, then make one consolidated commit/push when the planned batch is ready.
