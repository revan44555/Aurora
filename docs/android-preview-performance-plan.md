# Android Preview Performance and Zero-Copy Plan

Status: implementation plan derived from the Concat 0.2.8 Android 15 / OPPO CPH2565 diagnostic log captured on 2026-12-18. This document is a plan, not a claim that the runtime work is complete.

## Verified baseline

- Device: OPPO CPH2565, Android 15 / API 35, ARM64, 8 CPU threads, Adreno 610.
- The compositor reports Vulkan on Adreno 610 and preview warmup succeeds.
- The tested source is H.264 1920x1080 at 30 FPS, 14.466667 seconds.
- Initial playback reaches approximately 28-32 displayed FPS in several one-second summaries, but render p95 is commonly about 20-30 ms against a 16.67 ms 60 Hz display interval.
- Later playback regresses to 13.31 FPS; the same interval reports 17 skipped frames, engine request p95 207.02 ms and render-total p95 207.46 ms. The next interval reports 18.72 FPS and 11 skipped frames.
- A GPU readback wait of 65.038 ms is reported for a 1080x608 output.
- Three readers are already decoding through MediaCodec; additional decode is reported to fall back to software.
- In the worst playback interval, prepared-frame hits are zero and all 14 requests are on-demand.
- Native heap rises to approximately 385 MB and process PSS to approximately 519 MB before memory trim releases approximately 87.5 MB of managed source cache.
- Scrub copy reports 218 frames in 31.4 seconds.

These observations identify several correlated bottlenecks. The log alone does not establish a single root cause for the late playback regression.

## Phase 0 — Keep Android validation attached to main

- Run the Android HAL compile probe on pushes to `main` when the Android render/media sources or workflow change.
- Retain `workflow_dispatch` for manual validation.
- Treat cross-compilation and CPU-only lifecycle tests as compile/contract validation only; they do not prove runtime AHardwareBuffer import or synchronization.

Acceptance:
- A change to the Android render/media code on `main` starts the Android HAL probe.
- The probe passes formatting, CPU lifecycle tests, Android ARM64 cross-compilation for the default and experimental AHB feature configurations.

## Phase 1 — Instrument and isolate the playback regression

Before changing scheduling policy, add bounded structured measurements around each frame:
- source lookup/cache hit or miss and eviction reason;
- decode queue wait, decoder identity, hardware/software path, decode duration;
- prefetch scheduling time, queue depth, prepared-frame hit/miss, on-demand reason;
- compositor encode/submit duration, GPU completion wait, readback/map duration;
- presentation deadline, actual presentation time, skipped/dropped frame reason;
- native buffer bytes by owner and outstanding frame/lease count.

Use monotonic timestamps and one frame/request correlation identifier across Kotlin, Rust, decoder and compositor boundaries. Keep aggregate one-second summaries, but preserve the slow-frame sample and its stage breakdown. Avoid per-frame INFO logging in production.

Acceptance:
- A repeat of the same 1080p30 test can attribute the long-tail frame to decode, queueing, compositor/GPU, readback, or presentation rather than only reporting total engine request time.
- The prepared-frame zero-hit interval has an explicit reason (not merely a count).

## Phase 2 — Stabilize decoder admission and fallback

- Audit the MediaCodec reader/decoder seat limit and make the limit explicit per device/codec, rather than allowing uncontrolled readers to spill into software.
- Reuse compatible decoder sessions where safe; close idle sessions deterministically.
- Make hardware-to-software fallback observable per stream and per reason. Do not silently move active playback to software without recording the transition.
- Ensure seek/flush generations reject stale decoder callbacks and stale frames.
- Do not assume that increasing MediaCodec concurrency is faster: measure decoder throughput, output-surface constraints, memory pressure and queue wait on the target device.

Acceptance:
- Concurrent decode never exceeds the device policy.
- The test log records every hardware/software transition and the reason.
- A 1080p30 playback test does not suffer an unexplained software-decoder burst.

## Phase 3 — Repair prefetch and frame scheduling

- Trace why `prepared_frame_hits` reaches zero and why all requests become on-demand in the late interval.
- Separate playback-critical work from poster, filmstrip, waveform, proxy and artwork jobs; prevent background work from starving playback.
- Bound queue depth and apply backpressure rather than allowing stale prefetch work to accumulate.
- Schedule prefetch using measured decode latency and playback direction/speed; cancel work from old seek generations.
- Retain a small, measured ready-frame window around the playhead. Tune it against memory budget and decoder capacity.

Acceptance:
- Prepared-frame hits remain high during steady playback.
- Playback-critical queue wait stays bounded.
- Seeking and reverse playback do not allow stale prefetch results to enter the current generation.

## Phase 4 — Remove avoidable GPU readback from preview

Current `WgpuCompositor::composite` / readback output is appropriate for CPU consumers such as export, while `composite_texture` is the GPU-resident output seam. The preview path must be audited to establish whether it can consume a texture on the same WGPU device or whether Android Surface ownership forces a different route.

Preferred order:
1. Keep export and CPU consumers on the existing readback path.
2. For preview, keep the compositor output GPU-resident and present it through a Surface path that shares the exact compatible Vulkan device/queue ownership contract.
3. If the Android Surface cannot directly consume that texture, implement an explicit AHardwareBuffer interop path rather than adding another CPU copy.
4. Measure GPU completion separately from CPU mapping/readback; do not block the UI/render thread waiting for a GPU fence.
5. Keep the current CPU/readback route as a fallback for unsupported devices and formats.

Acceptance:
- The normal supported Android preview path has no per-frame GPU-to-CPU readback or Bitmap copy.
- GPU/CPU synchronization is explicit and bounded; no buffer is reused or released while GPU work is in flight.
- Unsupported devices reliably use the fallback path.

## Phase 5 — Complete AHardwareBuffer import only behind strict gates

The current AHB code is bootstrap/query and prototype infrastructure. It is not a completed decoder-to-compositor path.

Required sequence:
1. Establish a real MediaCodec output Surface / ImageReader producer contract and retain an owned Java Image or independently acquired AHardwareBuffer reference.
2. Pair images to decoded frames by raw producer timestamp and decoder generation; do not use callback arrival order or editor-relative timestamps.
3. Implement Vulkan AHardwareBuffer external-memory import using queried allocation size and memory-type bits.
4. Validate concrete-format and Android external-format paths separately. For external formats, implement Vulkan YCbCr conversion with the queried model, range, component mapping and chroma offsets.
5. Implement producer/consumer queue-family ownership transitions, acquire/release synchronization and GPU completion fences.
6. Tie Image/AHardwareBuffer release to GPU completion; reject early release, stale generation and double release.
7. Wrap the imported image in a compositor sampling path. If WGPU cannot safely represent the external image, keep the import/sampling operation in a narrowly scoped Vulkan interop layer instead of pretending it is an ordinary WGPU texture.
8. Exercise device-loss, seek, flush, decoder restart, Surface destruction and app background/foreground transitions.

Acceptance:
- No CPU pixel readback/copy in the steady-state preview path.
- No use-after-free, early release, stale frame, queue ownership or synchronization validation errors.
- Correct colour output for supported YUV formats and HDR/SDR combinations.
- Tested on physical Android hardware, including Adreno 610; unsupported formats/devices fall back safely.

## Phase 6 — Memory and adaptive-quality tuning

- Track bytes held by source cache, decoded frames, Image/AHardwareBuffer leases, staging/readback buffers and compositor texture pools independently.
- Keep a bounded decoded-frame cache; avoid evicting frames needed by active playback.
- Ensure memory trim releases only idle resources and does not trigger a synchronous cache rebuild on the playback critical path.
- Tune preview scale using measured end-to-end frame latency and presentation deadlines. Do not promote quality while p95/p99 latency exceeds the target.
- Treat GC and native heap as separate measurements; do not attribute native allocations to Java heap/GC.

Acceptance:
- Long playback does not show monotonic native-memory growth.
- Memory trim does not create a large playback hitch.
- Adaptive scale stabilizes at the highest quality that meets the device's frame deadline.

## Validation matrix

Run at minimum:
- 1080p30 H.264, 14-60 seconds, single stream;
- multiple simultaneous clips/readers;
- repeated seek/scrub and rapid seek reversal;
- software-only fallback;
- supported and unsupported AHB formats;
- Surface recreation and app background/foreground;
- sustained playback long enough to observe thermal and memory behaviour.

Record device model, Android API, GPU/driver, codec name, resolution, FPS, refresh rate, preview scale, thermal status and build commit for every run.

## Performance targets

These are engineering targets, not current results:
- 30 FPS source: steady-state presentation near 30 FPS with no sustained frame starvation.
- 60 Hz display: render/presentation work should fit the 16.67 ms display interval where 60 Hz presentation is expected; for 30 FPS playback, missed alternate refreshes are expected, but 33.33 ms frame cadence must remain stable.
- p95/p99 frame latency must be reported separately for decode, queue, GPU, readback and presentation.
- No per-frame GPU readback or CPU Bitmap copy on the validated zero-copy preview route.
- Bounded decoder count, queue depth, cache bytes and outstanding buffer leases.

## Non-goals and safety rules

- Do not remove the CPU fallback until the GPU path is validated on real devices.
- Do not claim zero-copy based on Vulkan initialization, AHB extension availability, metadata query, or CPU-only lease tests.
- Do not increase decoder concurrency or cache budgets without measurements.
- Do not merge an AHB runtime path before Android ARM64 CI and physical-device validation pass.
