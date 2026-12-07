# Android export performance: architecture decision

Date: 2026-12-06
Target: Aurora / Concat Android export
Status: Phase A partially implemented; CI/device validation and later phases remain

## Executive decision

Do not treat asynchronous map_async as the complete fix. It removes a blocking wait from the render call only if the export pipeline can keep multiple frames in flight. The practical design is a bounded three-stage pipeline:

1. timeline preparation and decoding;
2. GPU compositing plus readback submission;
3. CPU frame conversion and hardware encoding.

Use a bounded readback ring (start with 3 slots; benchmark 2/3/4) and preserve frame order. A slot is reusable only after its map has completed, its mapped range has been copied into owned frame memory, and it has been unmapped. Apply backpressure when all slots are occupied. Keep a synchronous fallback for GPU loss, mapping failure, cancellation, HDR, and unsupported effects until parity is proven.

In parallel, design an Android-only direct-to-encoder-surface path as the eventual high-performance route. Android MediaCodec exposes createInputSurface() for encoders; frames can be supplied by a hardware-accelerated renderer instead of CPU input buffers. This can remove the full RGBA GPU-to-CPU readback and the CPU RGBA-to-YUV conversion. It is a separate backend project, not a safe one-line change: timestamp propagation, Surface lifecycle, color/HDR metadata, muxing, cancellation, and device compatibility all need explicit handling. The current wgpu/Vulkan renderer cannot be assumed to target a MediaCodec Surface correctly without an Android-specific interop layer.

## What the public competitor evidence does and does not say

### CapCut

CapCut's public help material documents export choices and device-dependent resolution availability, and recommends reducing output resolution when mobile hardware is constrained. It does not publish its mobile render graph, GPU API, readback strategy, encoder input mode, or internal scheduling design. Therefore this document makes no claim that CapCut uses a particular Vulkan, OpenGL, Metal, or zero-copy implementation.

The useful product-level comparison is that CapCut exposes device-dependent export capability and output settings rather than promising identical export modes on every phone. Aurora should likewise query and validate actual codec capabilities and choose a safe path per device.

### Kdenlive / MLT

Kdenlive documents MLT as the engine responsible for applying effects to timeline clips, with Kdenlive acting as the UI. This supports separating the editor UI from a dedicated timeline/render engine. It does not establish that Kdenlive's Android/mobile pipeline is comparable to Aurora's.

### Android platform

Android's MediaCodec API explicitly supports an encoder input Surface via createInputSurface(). The Surface must be fed by a hardware-accelerated API. The API also requires EOS signalling with signalEndOfInputStream() for this input mode. This is the strongest public platform-supported route to avoid handing every final frame to the encoder as a CPU byte buffer.

## Aurora code-path findings on main

Repository revision inspected: 646509591db0f1bcdfb9aceb5656e5b9a6b40566.

### Implementation status on main (2026-12-07)

The encoder worker, bounded asynchronous GPU readback pipeline, and reusable encoder output AVFrame are now present on `main`. This is not yet a validated performance release:

- `concat-export/src/lib.rs` opens and uses the FFmpeg encoder on a dedicated `aurora-export-encoder` thread.
- `concat-media/src/encode.rs` now retains both the RGBA input frame and the encoder-format YUV output AVFrame for the encoder lifetime. Before reusing the output AVFrame it calls `av_frame_make_writable`, because libavcodec may still hold a reference to a submitted frame. This avoids unconditional pixel-buffer allocation per frame when the buffer is writable; when the encoder retains a reference FFmpeg may still allocate/copy to preserve correctness. Slow-frame diagnostics expose `output_frame_was_writable` and `make_writable_us`; sampled events are also emitted whenever the encoder retained the prior frame and the output buffer had to be detached, even if that operation took less than 50 ms. The software-encoder regression test now checks the preallocated YUV frame format and dimensions and writes multiple frames. This is allocation reuse, not GPU YUV conversion, and no speedup has yet been measured.
- Encoder completion now emits one `encoder.summary` record with the actual encoder pixel format and color range, total frame count, and cumulative RGBA copy, output-frame writable/detach, RGBA-to-YUV conversion, and send/drain microseconds. This aggregate makes it possible to quantify the current CPU conversion cost over a whole export rather than infer it from sampled slow frames. It is diagnostic only; no speedup is claimed.
- The encoder worker receives frames through a bounded synchronous channel with capacity 2. Slow-frame diagnostics distinguish `encoder_queue_wait_us` from cumulative `encoder_busy_us_total`; the latter is the worker's completed `write_frame` time observed at log time, not a per-frame duration.
- `concat-render/src/compositor.rs` now exposes `submit` and ordered `collect` operations. The GPU implementation gives each submitted frame its own staging buffer and map callback, retaining the submission index, dimensions, padded row stride, SDR/HDR depth, signal and alpha policy until collection.
- The GPU readback ring is capped at 3 slots. The export loop currently keeps at most 2 frames in flight, collects in submission order, and applies backpressure before submitting more work.
- Normal export frames use the asynchronous path. Packaged transitions remain synchronous because their two-stage composition is not yet part of the submit/collect interface.
- A GPU readback or submission failure marks the compositor unusable. The export replaces it and redraws queued plans in order. HDR readback remains RGBA16 and uses the same ordered path; it has not been converted to 8-bit YUV.
- Cancellation abandons the compositor's pending readback buffers by dropping the compositor and tells the encoder worker to discard frames still queued. A frame already executing inside FFmpeg is allowed to finish before the worker joins.
- The GPU's original synchronous `render_and_read()/read_back()` path remains for preview and synchronous composition. GPU-side YUV conversion and Android MediaCodec Surface input are not implemented.
- **Important encoder finding:** `concat-media/src/encode.rs` already selects `Pixel::NV12` for 8-bit hardware encoders and `Pixel::P010LE` for 10-bit hardware encoders; software encoders select `YUV420P` / `YUV420P10LE`. The current bottleneck is not the encoder's accepted pixel format: it is that the compositor reads back RGBA and `libswscale` performs the RGB-to-NV12/P010 conversion on the CPU before `avcodec_send_frame`. Therefore the next phase must deliver a GPU-produced YUV frame to the existing hardware encoder path, rather than introduce another encoder pixel format or convert NV12 back to RGBA.
- The SDR compositor working space is linear-light Rec. 709 in `Rgba16Float`; its current resolve clamps to 0..1 and applies the existing 1/2.4 transfer before returning RGBA8. The scaler then applies BT.709 coefficients and the requested full/limited range. HDR resolve converts to Rec. 2020 and emits HLG/PQ code values in a 16-bit RGBA frame; the scaler then converts these to P010 with BT.2020 coefficients. A GPU YUV path must preserve these two distinct signal pipelines and the export's range metadata; applying the SDR matrix to HDR or applying the transfer function twice is a correctness regression.
- wgpu 30 documents native NV12/P010 texture formats, but both require optional device features and even dimensions. They cannot be assumed available on every Android adapter. The portable first implementation should use a compute shader writing explicit Y and interleaved UV planes into a storage buffer, with adapter/device capability checks and the current RGBA+swscale path as a fallback. This avoids depending on optional multi-planar texture support. For odd dimensions, chroma plane dimensions and row strides must use checked ceil division, and encoder compatibility must be verified on actual MediaCodec implementations.
- Asynchronous readback diagnostics now separate `wait_us` (time spent polling the oldest GPU submission), `map_ready_us` (map callback timestamp relative to submission), `copy_us` (mapped-buffer to owned RGBA frame copy), and `submit_to_collect_us` (end-to-end latency). Each slow record also includes queue depth, raw frame bytes, and padded staging bytes. These are event samples, not percentile aggregates.
- Both synchronous and asynchronous GPU readback paths now allocate output pixel vectors with capacity and append only the copied row bytes. This avoids zero-initializing an entire RGBA/RGBA16 frame before overwriting every pixel from the mapped staging buffer. Opaque output still forces alpha to 255; see-through output preserves alpha. The asynchronous odd-width test checks exact pixel values and row-padding handling.

A GPU test now covers three simultaneous submissions, row padding on odd output dimensions, ordered collection, and backpressure on a fourth submission. The test has been added but has not yet completed in CI. Recent Release workflow attempts were cancelled before the Rust build step; there is no successful build result for this revision yet. No physical-device benchmark has been run, so no speedup is claimed.


## Recommended implementation sequence

### Phase A — bounded asynchronous readback pipeline (cross-platform, first)

1. Add an owned pending-readback abstraction to the compositor API. It must carry the staging buffer, map completion receiver, output dimensions, padded row stride, SDR/HDR format, alpha policy, and frame index/PTS.
2. Change the export loop to allow at most 3 pending readbacks. Submit the next GPU frame while earlier frames map/copy/encode. Drain strictly in frame-index order.
3. Use PollType::Poll while there is useful CPU work; wait only when the oldest queued frame must be delivered and has not completed. Never spin: use a bounded wait/backoff.
4. Separate map completion, GPU wait, mapped-byte copy, RGBA-to-YUV conversion, encoder send/drain, and queue wait in diagnostics. The current slow-event log separates GPU wait, mapped copy, and submit-to-collect latency; map-callback readiness and encoder conversion percentiles remain to be added.
5. Bound memory. A 1080x1440 RGBA8 frame is 6,220,800 bytes (~5.93 MiB); three slots are ~17.8 MiB before HDR buffers and intermediate textures. Derive slot count/budget from resolution and memory class, and apply backpressure.
6. Preserve fallback behavior. Do not silently drop frames, reorder timestamps, or return partially mapped memory. Cancellation must drain/unmap or safely abandon all in-flight slots.
7. Keep transition/treatment paths correct. Packaged transitions may render two stages and combine them; the asynchronous abstraction must cover this or explicitly use a synchronous fallback for those frames.

### Phase B — GPU YUV output and encoder handoff (next implementation target)

1. Add a typed owned YUV frame in the core frame layer. It must identify NV12 or P010, dimensions, plane row strides, byte lengths, color range, matrix/primaries, transfer, and frame index/PTS. Validate all arithmetic with checked operations; never infer layout from a packed byte length.
2. Add a GPU compute resolve from the compositor's final working texture. SDR: preserve the existing clamp and 1/2.4 output transfer, then apply BT.709 RGB-to-YUV with the exact requested full/limited range. HDR: preserve the current Rec.2020 HLG/PQ output encoding, then apply BT.2020 non-constant-luminance conversion to P010. Do not tone-map HDR in the YUV pass.
3. Write Y and interleaved UV into a bounded GPU storage buffer with explicit, aligned plane strides. Chroma must be downsampled from the correctly encoded 2×2 luma footprint using the selected chroma siting. Handle odd dimensions with ceil-divided chroma dimensions; never assume NV12/P010 texture feature support.
4. Extend the asynchronous compositor result to return owned YUV planes without constructing an intermediate RGBA `Frame`. Keep synchronous preview, transition composition, and unsupported-device fallback on the current RGBA path until parity is proven.
5. Extend the encoder worker message and `FrameSink` contract to accept YUV frames. On hardware encoders, copy NV12/P010 planes directly into FFmpeg's already-selected NV12/P010 AVFrame using FFmpeg's allocated line sizes. On software fallback, use a YUV-to-planar conversion (NV12→YUV420P; P010→YUV420P10LE) rather than round-tripping through RGB. Keep the current RGBA+swscale route as a fallback and a comparison oracle.
6. Preserve PTS/order, range and color metadata on both frame and stream. The worker must own each YUV buffer until `avcodec_send_frame` has accepted it; the bounded queue remains the memory governor.
7. Add deterministic color-vector tests (black, white, neutral grey, saturated primaries, near-black/near-white), full/limited range tests, BT.709/BT.2020 tests, odd dimensions, plane stride tests, alpha compositing, HLG/PQ transfer tests, and GPU-vs-current-swscale tolerance tests before enabling the path by default.
8. Benchmark the YUV path against the current RGBA+swscale path on the same adapter/device. Keep it capability-gated unless it improves p50/p95 without harming output quality, peak memory, or export reliability.


### Phase C — Android direct Surface encoder (separate backend)

1. Add a MediaCodec surface-input encoder sink behind a capability-gated Android interface.
2. Render the final composition into the encoder Surface through a supported hardware path (likely an EGL/GLES final compositor or a carefully validated Vulkan/ANativeWindow interop implementation). Do not assume a wgpu surface's presentation timestamp automatically becomes the media PTS.
3. Set monotonically increasing presentation timestamps in nanoseconds through the selected renderer's supported Surface presentation API (for EGL, `eglPresentationTimeANDROID`; for Vulkan, only a verified supported presentation path). Do not confuse display scheduling timestamps with media PTS; prove the timestamps reaching MediaCodec and the muxed track. Verify exact frame count/duration and call `signalEndOfInputStream()` only after the last rendered frame has been queued.
4. Set the encoder Surface buffer dataspace where supported (`ANativeWindow_setBuffersDataSpace`, API 28+) and verify that the codec/container metadata actually preserves the intended color standard, transfer and range. A dataspace tag alone is not proof of correct pixel values or HDR metadata.
5. Drain encoded output asynchronously and mux it with audio while preserving codec configuration data and output format changes.
6. Gate by codec capabilities, API level, GPU backend, resolution, and pixel format. Keep the existing FFmpeg buffer-input path as fallback.
7. Validate SDR first. Add HDR only when the Surface path can preserve 10-bit format, transfer characteristics, primaries, mastering metadata, and content-light metadata end to end.

## Required benchmark and correctness matrix

Run on the same device and same project before/after, with thermal state and background load recorded:

- 720p30 SDR, 1080p30 SDR, 1080p60 SDR;
- one clip, multiple overlapping clips, effects/treatments, packaged transition;
- long export (at least 3–5 minutes);
- cancellation during GPU submission, map pending, and encoder backpressure;
- device loss / map failure;
- HDR separately, not inferred from SDR results.

Record p50/p95/p99 for prepare/decode, GPU submit-to-map-ready, mapped copy, color conversion, encoder send/drain, total frame time, queue depth, peak PSS/native memory, thermal state, output frame count, and audio/video duration. Compare output frames with the current synchronous path (SSIM plus pixel/color checks); require no missing/reordered frames and no timestamp drift.

## Acceptance criteria

- No frame drops or reorder; exact expected frame count and duration.
- Output color, alpha behavior, HDR tags, and audio sync unchanged.
- Bounded memory with a hard maximum queue depth.
- Cancellation and GPU/device failures terminate cleanly.
- The same device/project benchmark demonstrates a statistically meaningful improvement in p50 and p95 export frame time. Do not claim a speedup from a synthetic benchmark alone.

## Sources

- CapCut export settings / device-dependent resolution: https://www.capcut.com/help/export-videos-in-capcut
- CapCut mobile export troubleshooting: https://www.capcut.com/help/video-lagging-after-export
- Android MediaCodec input Surface: https://developer.android.com/reference/android/media/MediaCodec#createInputSurface()
- Android NDK NativeWindow: https://developer.android.com/ndk/reference/group/a-native-window
- Khronos mobile tile-based rendering guidance: https://docs.vulkan.org/guide/latest/tile_based_rendering_best_practices.html
- Kdenlive / MLT architecture: https://github.com/KDE/kdenlive/blob/master/dev-docs/architecture.md
- wgpu texture format requirements for NV12/P010 (optional features; even dimensions): https://docs.rs/wgpu/latest/wgpu/enum.TextureFormat.html
- wgpu feature support notes: https://docs.rs/wgpu/latest/wgpu/struct.Features.html
- FFmpeg P010 pixel format definition: https://www.ffmpeg.org/doxygen/7.1/pixfmt_8h.html
- FFmpeg swscale range and colorspace API: https://www.ffmpeg.org/doxygen/trunk/group__libsws.html
- ITU-T H.273 (2024), matrix coefficients and video signal identification: https://www.itu.int/rec/T-REC-H.273-202407-I
- BT.709 RGB-to-YCbCr coefficients: https://registry.khronos.org/DataFormat/specs/1.4/dataformat.1.4.pdf
- BT.2020 RGB-to-YCbCr coefficients: https://registry.khronos.org/DataFormat/specs/1.4/dataformat.1.4.pdf
- Android ANativeWindow dataspace and Surface ownership APIs: https://developer.android.com/ndk/reference/group/a-native-window
- Android MediaCodec Surface EOS behavior: https://developer.android.com/reference/android/media/MediaCodec#signalEndOfInputStream()
- EGL Android presentation timestamp extension: https://android.googlesource.com/platform/frameworks/native/+/master/opengl/specs/EGL_ANDROID_presentation_time.txt
