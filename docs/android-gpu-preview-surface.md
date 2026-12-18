# Android GPU preview surface

Status: implementation design; no runtime path is enabled by this document.

## Goal

Remove the Android live-preview GPU-to-CPU readback and the Kotlin
`Picture.rgba -> Bitmap.copyPixelsFromBuffer` copy, while preserving the
existing decoder, reader-pool, cache, prefetch, playback clock, and scrub
scheduler. Keep the current CPU preview as a fallback and for still-image
operations such as cover generation.

## Repository facts

- The workspace pins `wgpu = "30"`; Cargo.lock resolves `wgpu 30.0.1`.
- `concat-host` gates `Monitor::frame_sources` and `Monitor::texture_of`
  behind its `gpu` feature (`concat-host/gpu` enables
  `concat-export/gpu` and `concat-render/gpu`).
- Android currently depends on `concat-host.workspace = true` without that
  feature, and creates `Monitor::new()`.
- The regular monitor path calls `PreviewSources::pixels()`, which draws on
  the headless WGPU compositor and reads the result back as `Vec<u8>`.
- `WgpuCompositor::render_texture()` already returns an RGBA8 texture that
  remains on the GPU. `WgpuCompositor::with_device()` can build the
  compositor on a caller-owned device/queue.
- `Monitor::frame_sources()` is intentionally worker-safe; `texture_of()`
  must run on the one thread that owns/submits to the device queue.
- Android currently exposes a UniFFI `Picture` and Compose `ImageBitmap`
  presentation path.

## Proposed ownership and call flow

1. Kotlin hosts a `SurfaceView` in the preview area. A
   `SurfaceHolder.Callback` reports create/change/destroy.
2. On create, JNI receives the Java `Surface` and obtains an owned
   `ndk::native_window::NativeWindow` using
   `NativeWindow::from_surface(env, surface)`.
3. Create a WGPU `Instance`, then create a surface from the owned
   `NativeWindow`. Prefer WGPU's safe `Instance::create_surface(window)`
   path: `NativeWindow` implements raw-window-handle 0.6 when ndk's
   `rwh_06` feature is enabled. The surface must own/retain the window for
   its entire lifetime; do not store a borrowed raw pointer without an
   explicit lifetime owner.
4. Request the adapter with `RequestAdapterOptions.compatible_surface`
   set to this surface. Create the device/queue from that adapter and
   configure the surface using its capabilities. Use a supported format
   and guaranteed `Fifo` presentation initially; use a low frame-latency
   setting only after measuring it on devices.
5. Build the preview compositor on that exact device/queue. The monitor
   must retain the same device-backed compositor for `texture_of()`.
6. Keep source preparation on the existing bounded worker path:
   `frame_sources(clips, settings, spec)`. Perform GPU submission and
   surface presentation on one serialized render thread only.
7. First milestone: call `texture_of()` and present its returned texture
   through a GPU-only fullscreen pass into the acquired surface texture.
   This removes GPU readback, UniFFI pixel transfer, and Bitmap copying.
   Second optimization: make the compositor resolve directly into the
   acquired surface texture where formats and pipeline design permit,
   removing the extra GPU-to-GPU blit.
8. On resize, reconfigure only after outstanding surface textures have been
   dropped. On destroy, stop submissions, drop the WGPU surface, then release
   the native window. Handle `Lost`, `Outdated`, `Timeout`, and
   `OutOfMemory` distinctly.
9. Keep the current `frame()` / `Picture` route for fallback, snapshots,
   covers, and unsupported devices.

## Files expected to change

- `src/crates/capcraft-android/Cargo.toml`: enable
  `concat-host/gpu`; add direct `wgpu.workspace = true`; add Android-only
  `ndk = { version = "0.9", features = ["nativewindow"] }`.
- `src/crates/capcraft-android/src/android.rs`: JNI entry points for
  surface lifecycle and owned `NativeWindow` acquisition.
- `src/crates/capcraft-android/src/lib.rs`: own a preview-surface manager
  in process context; do not expose raw GPU texture handles through UniFFI.
- `src/crates/capcraft-android/src/session.rs`: expose GPU preview source
  preparation / presentation entry points without changing motion,
  prefetch, or frame scheduling semantics.
- `src/crates/concat-host/src/preview.rs`: support attaching/replacing a
  surface-bound GPU compositor to the existing monitor without replacing
  its reader pool or plan cache.
- `src/crates/concat-render/src/gpu.rs`: create a surface-compatible
  adapter/device, configure/reconfigure the surface, and add GPU-only
  texture-to-surface presentation (then optionally direct resolve).
- `src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/ui/editor/EditorScreen.kt`:
  host a `SurfaceView`, preserve Compose overlays and existing CPU fallback.
- Kotlin native bridge / generated UniFFI bindings only if the chosen JNI
  lifecycle API requires it; avoid passing WGPU resources through UniFFI.

## Correctness constraints

- One serialized queue-submission owner. Do not submit the same Vulkan queue
  concurrently from preview, export, and UI render threads.
- Keep the `NativeWindow` alive until after the WGPU surface is dropped.
- Never reconfigure a surface while a `SurfaceTexture` is still alive.
- Keep playback `Ahead`, `Motion.PLAYING`, scrub `Motion.SCRUBBING`,
  cache, and prefetch behavior unchanged in the first milestone.
- Preserve SDR/HDR/tone-map and alpha semantics. Surface formats may differ
  from the compositor's RGBA8 format; the presentation pipeline must account
  for that explicitly.
- A CPU fallback must remain available after surface loss, device loss, or
  unsupported surface capabilities.

## Validation gates

1. Android arm64 debug and release builds.
2. Unit/integration tests for surface lifecycle state transitions and resize.
3. Device tests for create/destroy/recreate, pause/resume, rotation, scrub,
   playback, transitions, overlays, SDR/HDR, and device-loss fallback.
4. Instrument that the GPU path does not create `Picture.rgba` and does not
   call `Bitmap.copyPixelsFromBuffer` for live preview.
5. Compare frame pacing, dropped frames, CPU time, memory bandwidth, and
   end-to-end input-to-photon latency against the current path.

## Non-goals for milestone 1

- Importing decoder output via `AHardwareBuffer`.
- Direct MediaCodec Surface decoder output.
- GPU-to-MediaCodec zero-copy encoding.
- Rewriting the decoder, reader pool, or playback scheduler.
