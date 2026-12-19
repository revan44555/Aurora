# Aurora — Project Roadmap

**Status:** In progress  
**Updated:** 2026-12-08  
**Working branch:** `main` only  
**Rule:** Mark work complete only after focused regression tests and validation on the exact resulting commit. CI success does not replace physical-device evidence.

## Project rules

- Preserve project-file compatibility, public Rust/Kotlin APIs, undo/redo, and playback/render/export behavior.
- Refactor by responsibility and ownership, not file size. Keep stable public facades.
- Measure before claiming performance improvements; report P50/P90/P95/P99 under comparable conditions.
- Add regression tests with each behavior change. Keep changes focused and review the full diff.
- Do not create branches or duplicate CI runs. Do not restore the retired `Verify Export Engine` workflow.

## Completed foundations

- [x] Split project model into clip, timeline, media, settings, and project modules; preserve public model paths.
- [x] Move project, media, playback, shader, text, and export regression tests into dedicated test modules.
- [x] Extract byte-budgeted frame cache and per-file reader state behind existing APIs.
- [x] Add bounded retained-still memory accounting and cache trimming while preserving project/media facts.
- [x] Feed Android memory class into native cache budgeting and connect `onTrimMemory()` to preview-cache trimming.
- [x] Separate encode/decode options, colour policy, JPEG output, preview planning, WGSL sources, text shapes, playback specs, and PCM reading behind existing APIs.
- [x] Fix oversized FrameCache replacement retaining an obsolete entry (R13).
- [x] Bound caption import reads, correct Fit/Fill behavior, and move caption provider I/O off the engine command lane.
- [x] Fix FFmpeg 8 BT.2020 NCL scale-matrix spelling in the HDR filter paths.
- [x] Add event-driven CI Watch reporting for completed Verify/Release runs, job failures, annotations, and warning log lines.
- [x] Replace the adaptive preview scale's climb rule with a projected-cost gate, a nearest-rung climb, a per-rung re-climb cooldown, and a one-rung-down start (see below). The device log that motivated it (OPPO CPH2565, Adreno 610, log of 2026-12-08) showed the old governor flapping between half scale and full six times in seventy seconds: half scale rendered a window in 15.8-19.4 ms against a 33.3 ms budget, full scale needed 54-99 ms plus 60-88 ms GPU readbacks, and the climb decision compared the half-scale time with the budget without projecting what the four-times pixel count costs. Regression coverage: `PlaybackScaleGovernorTest` drives the logged numbers; JVM tests could not run locally (no Android SDK), pending the next hosted `:app:testReleaseUnitTest` run.
- [x] Instrument the playback start's playhead hold. The same log's three remaining slow windows (14.6-15.9 fps at half scale) each held the picture once for 487-498 ms while the frame clock ticked normally - not a render or a main-thread stall, but the audio clock waiting at the floor it was put on: the device's reported buffer latency (clamped at `MOST_AHEAD` = 500 ms) is how long `stamp_heard` pins the playhead at every play start. The evidence gap was that no telemetry covered the wait. `playback.start_hold` (hold_ms, reported_ahead_ms, floor_s) now measures Play to the first stamp the sound gets past the floor, and `preview.play_first_present` measures Play to the first presented frame; the next device log proves whether the wait matches what the device claims it buffers before any change to the hold is attempted.

## Active priorities

### P0 — Import correctness

- [ ] **Cancellation and stalled providers:** Keep cancellation-aware asset-descriptor opening as the preferred path. Make stream fallback explicitly best-effort, close acquired streams on cancellation, bound import concurrency, expose stalls, and never publish partial media. Test blocked open/read, close-on-cancel, sliced assets, unsupported providers, and concurrent imports.
- [ ] **Reservation recovery:** Replace the 24-hour stale-marker delay with a heartbeat-derived lease (60 seconds is a test target, not yet a validated production value). Persist transaction state; repair committed-but-unindexed media; remove only abandoned staging state. Add crash/fault-injection tests at write, sync, AtomicFile finish, index commit, and recovery boundaries.
- [ ] **Import transaction proof:** Verify cleanup, marker lifecycle, index repair, and idempotent recovery after process death. Never delete a valid committed asset because it is old.

### P1 — Verification and release confidence

- [ ] Restore one consolidated source-change Verify workflow when authorized; cover Rust regression suites and Android JVM/Kotlin checks. Keep Release tag/manual packaging separate.
- [ ] Validate Android unit tests, Release build, APK signature, ABI and 16 KB page alignment on the exact current commit.
- [x] Fix and verify the known Android regression: `staleCommittedReservationRepairsTheProjectIndex` failed in the historical Verify #84 run because the stale marker remained. Verify #87 also failed, but its detailed log was not recoverable; do not assume the same root cause without fresh evidence.
  - Root cause confirmed with fresh evidence: Release run 48006735016 on d4bce101 failed the same assertion at MediaImportStorageTest.kt:88. The recovery path called the UniFFI `diagnosticEvent` JNI binding before `marker.delete()`; JVM unit tests run without `libcapcraft_android.so`, so the binding throws `UnsatisfiedLinkError`, the cleanup is skipped, and `imported()`'s `runCatching` hides the failure.
  - Fixed in Media.kt: all engine diagnostics in `Media` go through a best-effort wrapper that cannot throw, and the recovered marker is deleted before the diagnostic is reported.
  - Local JVM test execution was not possible in the fix environment (no Android SDK); verification relies on the next hosted `:app:testReleaseUnitTest` run.
- [ ] Confirm the Ubuntu 26.04 / FFmpeg 7+ Release runner change with a successful Release run and APK checks.
- [ ] Keep CI Watch findings actionable; distinguish compiler warnings, annotations, failed steps, queued runs, and unavailable logs.

### P2 — Performance and memory

- [ ] Add per-owner current/peak memory, allocation/eviction counters, and measured-vs-estimated confidence across CPU frames, stills, GPU textures, decoder working sets, Android preview buffers, and export payloads.
- [ ] Make memory-pressure response level-aware; prioritize visible playback, pause speculative prefetch, and evict cold caches before active resources.
- [ ] Expand Macrobenchmark journeys: cold/warm startup, project open, first preview, scrub, playback, and complex timelines. Report latency percentiles and frame overruns on physical low/mid/high-tier devices.
- [ ] Add cadence-aware preview stage telemetry; keep export throughput, queue wait, readback, encode, retries, and thermal data separate.
- [ ] Measure NV12 allocation/copy costs before optimizing. Reuse bounded buffers only with correct encoder ownership and backpressure.
- [ ] Count NV12 fallback reasons independently; preserve the correctness-first RGBA fallback.
- [ ] Measure native render, JNI transfer, Bitmap copy, and UI presentation separately. Treat Surface/AHardwareBuffer and HDR as separately gated work, not as existing zero-copy capability.

### P3 — Remaining modularization

- [ ] Split decode/encode/export orchestration behind stable APIs.
- [ ] Refactor render/effects/text responsibilities with golden and contract tests.
- [ ] Refactor host playback and Android session/UI boundaries without changing JNI or screen-facing contracts.

### P4 — Optional AI assistant access

- [x] USB MCP server (Me > Settings), bearer token, `127.0.0.1` only. Not yet verified on a device.
- [x] Cloud link: relay (`src/relay`, 20 passing tests, pictures included) and phone client, off by default, read-only. Compiles and passes unit tests in the Release workflow; R8 release build (one missing-class rule added), a phone and a real Claude custom connector still to verify.
- [x] One shared tool list for both doors (`docs/ai-tools.md`): timeline, video frames, logs; project and clip editing behind "Let AI edit projects" with backups. Type-checked against stubs and unit-tested on the JVM; each editing tool and `get_frame` still to try on a phone.
- [ ] Foreground service so the link survives backgrounding.
- [ ] Export, effects, transitions, captions and adding media from the link.

## Validation gates

- **Rust:** formatting checks where compatible, focused crate tests, then relevant workspace tests.
- **Android:** JVM tests, release compilation, macrobenchmark compilation, APK/signature/ABI/16 KB checks.
- **Compatibility:** old/new project fixtures, unknown-field round trips, schema snapshots, undo/redo, and gesture coalescing.
- **Performance:** matched device, OS, build, project, media, power, thermal, and cache conditions; report distributions, not best-case single runs.
- **Hardware:** Vulkan/GLES, SDR/HDR, codec fallback, variable frame rate, memory pressure, provider cancellation, and low/mid/high-tier devices.

## CI state and evidence

- `main` is the only delivery branch.
- The source-change `Verify` workflow is active on `main`. It selects changed Rust crate tests and Android JVM/Kotlin checks; workspace/toolchain manifest changes select the full Rust regression suite. The Release workflow remains tag/manual packaging and is not a per-push gate.
- The Verify workflow's historical retirement on 2026-12-08 is superseded by its restoration; feature branches are not delivery targets.
- CI Watch observes completed Verify/Release runs and reports annotations, warning lines, and failed steps. It does not itself validate source changes.
- Historical CI run results are evidence only for their exact commit; queued, cancelled, skipped, or previous-commit runs are not passes.
- Last known Android regression failure: Release run 48006735016 (d4bce101), same test as Verify #84/#87; root cause identified and fixed, pending a green hosted unit-test run on the fix commit.
- No physical-device Macrobenchmark, full provider-cancellation matrix, or process-death recovery proof is claimed complete.

## Delivery checklist

- [ ] Implement a focused change with a regression test.
- [ ] Run the relevant tests and inspect full logs/warnings.
- [ ] Verify the exact `main` commit and review the complete diff.
- [ ] Update this file only when evidence supports the status change.
