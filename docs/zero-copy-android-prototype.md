# Android zero-copy video prototype

## Status

Design note for Layer 2. This branch is intentionally based on `main`; it does not change the existing CPU decode or preview path. The physical-device Layer 1 baseline remains pending, so any prototype result must be treated as functional validation, not a measured performance improvement.

## Existing Aurora path

- Android MediaCodec is currently selected through FFmpeg's named decoders (for example, `h264_mediacodec`).
- Those decoders currently produce CPU-addressable frames for the FFmpeg filtergraph.
- The Android preview path ultimately builds a `Bitmap`; the WGPU compositor also has CPU upload/readback boundaries.
- The existing MediaCodec reader cap and software fallback must remain intact.

The Android-specific prototype must be opt-in and must not alter exports, thumbnails, still-image decoding, or unsupported filter paths.

## Proposed proof-of-concept data flow

```text
FFmpeg demux / packet feed
        |
        v
FFmpeg MediaCodec decoder (surface output)
        |
        | AVMediaCodecBuffer released with render=true
        v
Android Surface supplied by ImageReader
        |
        v
ImageReader Image (PRIVATE, bounded queue)
        |
        v
HardwareBuffer / AHardwareBuffer reference
        |
        v
Vulkan import on the compositor's Vulkan device
        |
        v
WGPU HAL external texture wrapper
        |
        v
GPU compositor
```

The first prototype should stop at each boundary and validate it independently. Do not combine decoder, Vulkan import, WGPU wrapping, and editor integration into one change.

## Decoder surface output

FFmpeg 8.1 exposes a public MediaCodec surface API in `libavcodec/mediacodec.h`:

- `AVMediaCodecContext` is a one-field structure containing the Surface reference. Allocate it with `av_mediacodec_alloc_context()`; do not duplicate its layout in Rust.
- `av_mediacodec_default_init(AVCodecContext *, AVMediaCodecContext *, void *surface)` creates a JNI global reference to the supplied Surface and stores the context in `AVCodecContext.hwaccel_context`.
- `av_mediacodec_default_free(AVCodecContext *)` deletes that global reference and frees the MediaCodec context. It must run while the owning codec context is still alive.
- Surface-backed output uses `AV_PIX_FMT_MEDIACODEC`.
- `av_mediacodec_release_buffer(AVMediaCodecBuffer *, int render)` returns a decoded output buffer to MediaCodec. Pass `render=1` exactly once to submit it to the configured Surface; the buffer is opaque and must not be treated as pixel memory.

The functions and structure are declared by FFmpeg's public header. The Rust side can use opaque FFI pointer types for `AVMediaCodecContext` and `AVMediaCodecBuffer`, avoiding any manually copied struct layout. The decoder must own the codec context and call `av_mediacodec_default_free()` before that context is dropped. On a seek/flush, buffers invalidated by the codec must not be rendered later.

References:
- https://ffmpeg.org/doxygen/8.1/mediacodec_8h.html
- https://ffmpeg.org/doxygen/8.1/structAVMediaCodecContext.html
- https://ffmpeg.org/doxygen/8.1/mediacodec_8c_source.html

Aurora's current MediaCodec decoder selection does not supply an output Surface. The first code change must introduce an explicit surface-output decode mode while preserving the current CPU-frame mode. `av_mediacodec_default_init()` itself creates a JNI global reference to the supplied Surface. Pair it with exactly one `av_mediacodec_default_free()` before the owning `AVCodecContext` is freed; do not add a second global reference unless a separate owner genuinely needs one. Decoder flush, seek, close, and fallback must release or recreate the FFmpeg-owned reference safely. The Rust decoder wrapper must retain a stable pointer to the owning `AVCodecContext` only for this cleanup, and its drop order must call the FFmpeg cleanup before freeing the codec context.

A rendered MediaCodec output buffer is not itself the WGPU texture. Rendering it to the ImageReader Surface is the hand-off that makes the corresponding Image available to the consumer. FFmpeg's MediaCodec decoder stores an opaque `AVMediaCodecBuffer *` in `AVFrame.data[3]`; its normal AVBuffer release callback discards an unrendered output buffer (`render=false`). The surface path must explicitly call `av_mediacodec_release_buffer((AVMediaCodecBuffer *)frame->data[3], 1)` exactly once before the frame is unreferenced. It must not copy or interpret the opaque pointer as pixel memory. This is the key behavioural difference from the current CPU-frame path.

## FFmpeg JNI bootstrap

FFmpeg's MediaCodec decoder obtains its Java VM through libavcodec's own
`av_jni_get_java_vm()` registry. Initializing `ndk-context` is not a
substitute: it maintains a separate Android context for native Rust
dependencies. Android's `JNI_OnLoad` now registers the process VM through
the public `av_jni_set_java_vm()` API before the library returns from load.
The call is idempotent for the same VM and rejects a different VM. Kotlin now calls
`NativeContext.start()` before the UniFFI engine initializer, ensuring
`System.loadLibrary()` triggers this registration before engine workers can
open a decoder.

This is a prerequisite for the existing named MediaCodec decoder path as
well as the future Surface-backed path. It does not itself create or attach
a Surface, and it does not prove that a device's MediaCodec decoder works.
The Android link and device smoke test must confirm that the FFmpeg build
exports the JNI registration symbol and that the first-picture probe
succeeds. If registration fails, `JNI_OnLoad` returns `JNI_ERR` rather
than allowing the app to proceed with a decoder whose JNI runtime is
uninitialized.

The `ffmpeg-sys-the-third` bindings currently generate from
`avcodec.h` but do not include FFmpeg's separate `jni.h`; the Android
module therefore declares only the stable C ABI of
`av_jni_set_java_vm(void *, void *)` directly. No FFmpeg structure layout
is copied or re-declared.

Reference:
- https://ffmpeg.org/doxygen/8.1/jni_8h.html

## ImageReader / HardwareBuffer

The app's current Android minimum API is 29. The prototype can therefore use Android's public ImageReader and HardwareBuffer APIs without lowering compatibility:

- Create an ImageReader with `ImageFormat.PRIVATE` and GPU sampled usage.
- Pass its Surface to the MediaCodec decoder.
- Acquire images on a dedicated consumer thread.
- Obtain the image's HardwareBuffer and retain the image/buffer until GPU use has completed.
- Bound the outstanding image count. Never block the decoder indefinitely because the consumer stopped acquiring images.
- On seek, decoder flush, or surface replacement, drain and close stale images before accepting frames from the new generation.

The native NDK alternative is `AImageReader_newWithUsage()`, `AImage_getHardwareBuffer()`, and explicit `AHardwareBuffer_acquire/release()`.

References:
- https://developer.android.com/ndk/reference/group/media
- https://developer.android.com/ndk/reference/group/a-hardware-buffer
- https://developer.android.com/reference/android/media/ImageReader
- https://developer.android.com/reference/android/media/Image

Important ownership rule: `AImage_getHardwareBuffer()` does not acquire a new AHardwareBuffer reference. The returned handle becomes invalid when its AImage or parent reader is deleted unless the buffer is separately acquired. Vulkan import also takes its own reference on successful memory allocation; the Rust wrapper must still keep the image/buffer alive until all queue work using it has completed.

## Vulkan import requirements

The import must use the exact Vulkan physical/logical device that WGPU uses. A second independent Vulkan device is not acceptable for the zero-copy path because a WGPU HAL texture must be created from the WGPU device's internal handle.

Required sequence:

1. Check that `VK_ANDROID_external_memory_android_hardware_buffer` is supported and enabled on the WGPU Vulkan device.
2. Query `VkAndroidHardwareBufferPropertiesANDROID` with `vkGetAndroidHardwareBufferPropertiesANDROID()`.
3. Query image-format support with `vkGetPhysicalDeviceImageFormatProperties2()` for the actual AHB format/usage.
4. Create an image matching the AHB dimensions, format or external-format metadata, tiling, usage, and sample count.
5. Import the AHB with `VkImportAndroidHardwareBufferInfoANDROID` in the `VkMemoryAllocateInfo` pNext chain and use the required dedicated allocation.
6. Bind the imported memory to the image.
7. Handle external/foreign queue-family ownership and acquire/release synchronization before sampling.
8. Use a YCbCr conversion sampler for external-format decoder buffers where required. Do not assume every decoder buffer is a regular RGBA or NV12 Vulkan image.

References:
- https://docs.vulkan.org/spec/latest/chapters/memory.html
- https://docs.vulkan.org/refpages/latest/refpages/source/vkGetAndroidHardwareBufferPropertiesANDROID.html
- https://docs.vulkan.org/refpages/latest/refpages/source/VK_ANDROID_external_memory_android_hardware_buffer.html

## WGPU 30 integration

Aurora pins `wgpu = 30` and its lockfile resolves `wgpu-hal = 30.0.1`.

The Vulkan HAL exposes:

- `Instance::init_with_callback()` to add instance extensions at creation.
- `Adapter::open_with_callback()` to add device extensions at creation.
- `Device::texture_from_raw()` to wrap a Vulkan image as a HAL texture.
- `Device::enabled_device_extensions()` to verify the extension actually enabled.

The callback API was added by upstream wgpu PR #7829:
https://github.com/gfx-rs/wgpu/pull/7829

After `open_with_callback()` returns, inspect
`OpenDevice.device.enabled_device_extensions()` and verify that both
`VK_ANDROID_external_memory_android_hardware_buffer` and
`VK_EXT_queue_family_foreign` are actually enabled before adopting the
device. An advertised extension and a successful open call are not a
substitute for checking the enabled-extension list that the HAL device
will use for subsequent import and ownership operations.

A wrapped image must be created from the same Vulkan device used by the HAL device. The AHB-backed memory and image must remain alive until the HAL drop callback fires and GPU work has completed. The HAL wrapper's `TextureMemory::External` mode is the ownership path to evaluate.

The current compositor selects its adapter through the high-level `wgpu::Instance` API. The Android-only bootstrap now opens a HAL device from that selected adapter and adopts it back through `Adapter::create_device_from_hal()`; the ordinary `request_device()` path remains the fallback. This is source-audited against wgpu 30.0.1 but still requires Android cross-compilation and a physical-device smoke test before it is considered validated.

References:
- https://docs.rs/wgpu-hal/30.0.1/wgpu_hal/vulkan/struct.Device.html
- https://docs.rs/wgpu/30.0.1/wgpu/struct.Instance.html
- https://docs.rs/wgpu/30.0.1/wgpu/struct.Device.html

## Synchronization and lifecycle invariants

- Do not call `AImage_delete()` or close the Java Image while the GPU can still sample its AHardwareBuffer.
- Keep the AHB reference alive through Vulkan memory allocation and all queued submissions.
- Do not reuse an ImageReader slot until the GPU completion primitive signals.
- Use explicit acquire/release barriers for the producer/consumer queue-family ownership model supported by the device.
- Never assume MediaCodec output, ImageReader callback, and GPU completion happen on the same thread.
- Tag each decoded image with a decoder generation and presentation timestamp. Discard late callbacks from an old generation after seek/reconfigure.
- On decoder failure, ImageReader failure, unsupported AHB format, Vulkan import failure, or device loss, close the surface path and resume through the existing CPU decoder path.
- Keep a strict cap on in-flight images and decoder sessions.

## Prototype milestones and acceptance criteria

### P0 — Surface decoder only

- Feed an ImageReader Surface to FFmpeg MediaCodec.
- Render one output buffer and acquire the corresponding Image.
- Verify dimensions, timestamp progression, format, and lifecycle through repeated start/stop/seek.
- CPU decode path remains unchanged and is still selected by default.

### P1 — AHardwareBuffer inspection

- Obtain the AHardwareBuffer from each Image.
- Log descriptor format, dimensions, layers, and usage.
- Verify reference ownership and that closing the Image does not invalidate a separately acquired AHB reference.
- Test bounded queue behavior and decoder back-pressure.

### P2 — Vulkan import

- Import one buffer on the compositor's Vulkan device.
- Sample it with a minimal Vulkan shader and validate the output.
- Test both ordinary Vulkan formats and external-format YCbCr if the device reports them.
- Confirm barriers, queue-family ownership, and teardown under validation layers where available.

### P3 — WGPU HAL wrapper

- Wrap the imported image with `texture_from_raw()`.
- Sample it in a minimal WGPU render pass on the same device.
- Verify no CPU readback or `queue.write_texture()` is involved in the input path.
- Confirm drop callback, image lifetime, and synchronization under repeated playback.

### P4 — Aurora integration

- Add a GPU-backed frame variant without replacing the existing CPU Frame.
- Route only compatible preview clips through the GPU path.
- Keep CPU fallback for FFmpeg filters, thumbnails, export, unsupported formats, and all failure cases.

No milestone is complete based solely on successful compilation. Device tests are required for the Android vendor/driver combinations Aurora supports.

## Known risks

- Decoder surface output may alter output ordering, buffering, and timestamp behavior relative to CPU output.
- Surface-backed frames may complicate exact frame selection during scrubbing and single-frame extraction.
- PRIVATE AHB formats can be implementation-specific and may require external-format YCbCr sampling.
- The WGPU HAL extension callback route is low-level and requires careful version pinning.
- AHB import support and usable decoder output formats vary by device/vendor.
- The ImageReader queue can stall or drop frames if the editor does not consume images at the correct rate.
- The existing FFmpeg filtergraph cannot consume a GPU-only frame without a CPU fallback or GPU filter implementation.

## Explicit non-goals for the first prototype

- HDR/P010 support.
- Replacing the entire FFmpeg filtergraph.
- GPU-only export.
- Removing CPU Frame support.
- Enabling the path by default on all Android devices.

## Exact FFmpeg wrapper and MediaCodec helper audit

The current workspace lockfile pins both `ffmpeg-the-third` and
`ffmpeg-sys-the-third` to `6.0.0+ffmpeg-9.0`. The wrapper's public
`Context` exposes `as_mut_ptr()` through its pointer trait, and
`decoder::Video` dereferences to the opened codec context. This is enough
to reach the existing `AVCodecContext` without copying its structure
layout. The wrapper's `Context::wrap(ptr, Some(()))` mode disables its
automatic `avcodec_free_context()`; do not use that mode unless an outer
owner explicitly frees the raw codec context.

The sys crate's bindgen header list includes `libavcodec/avcodec.h`,
`bsf.h`, `dv_profile.h`, and version-gated `avfft.h`; it does **not**
include `libavcodec/mediacodec.h`. The MediaCodec types and functions are
therefore not generated as Rust bindings by this dependency. An Android-only
module will need narrow `extern "C"` declarations for the opaque
`AVMediaCodecContext` and `AVMediaCodecBuffer` types and the public
functions. It must use the wrapper's existing `AVCodecContext` pointer
type, not redeclare any FFmpeg structure.

The FFmpeg 8.1 public signatures are:

- `av_mediacodec_alloc_context() -> AVMediaCodecContext *`
- `av_mediacodec_default_init(AVCodecContext *, AVMediaCodecContext *, void *) -> int`
- `av_mediacodec_default_free(AVCodecContext *) -> void`
- `av_mediacodec_release_buffer(AVMediaCodecBuffer *, int) -> int`

The upstream FFmpeg 8.1 implementation establishes the exact helper
ownership edge:

1. `av_mediacodec_alloc_context()` allocates the helper with
   `av_mallocz()`.
2. `av_mediacodec_default_init()` obtains a JNI environment and creates a
   global reference to the Surface. It assigns the helper to
   `avctx->hwaccel_context` only after that global reference succeeds.
3. If environment lookup or global-reference creation fails, the helper
   has not been attached to the codec context. The caller must free that
   unattached allocation with `av_free()`; calling
   `av_mediacodec_default_free()` cannot find it.
4. After successful initialization,
   `av_mediacodec_default_free()` reads
   `avctx->hwaccel_context`, deletes the global Surface reference, and
   frees that helper with `av_freep()`.
5. The successful cleanup function returns early if it cannot obtain a
   valid JNI environment. The surface owner must therefore arrange teardown
   on a thread where FFmpeg can obtain a valid JNI environment; otherwise
   the helper/global reference can remain allocated.

The surface decoder owner retains the opened decoder and its raw codec
context. FFmpeg 8.1 does not expose a public `avcodec_close()`; the public
`avcodec_free_context()` performs the internal codec close as part of
freeing the context. Teardown therefore calls
`av_mediacodec_default_free()` while the codec context is still alive,
then calls `avcodec_free_context()` to close the decoder and free the
context. On an initialization failure,
free only the unattached helper allocation. On every path, do not call
both deallocators for the same helper.

The FFmpeg documentation also specifies that
`av_mediacodec_release_buffer()` consumes the opaque output-buffer token
exactly once. It must not be interpreted as pixel storage, and its pointer
must not outlive the frame/session generation that produced it. The
surface-output path must explicitly render or discard each token before
unreferencing its AVFrame; flush invalidates outstanding tokens.

References:
- https://www.ffmpeg.org/doxygen/8.1/mediacodec_8h.html
- https://www.ffmpeg.org/doxygen/8.1/mediacodec_8c_source.html
- https://docs.rs/crate/ffmpeg-sys-the-third/6.0.0+ffmpeg-9.0/source/build.rs
- https://docs.rs/crate/ffmpeg-the-third/6.0.0+ffmpeg-9.0/source/src/codec/context.rs

## Separate Android Surface decoder source

The first decoder-side P0 implementation now lives in
`concat_media::decode::surface::SurfaceDecoder`, behind
`target_os = "android"`. It is opt-in and does not replace or modify the
existing CPU `Decoder` / `FrameSource` path.

- Opens the named MediaCodec decoder selected by the existing codec-ID and
  pixel-format classifier, with the caller's JNI Surface reference.
- Owns the raw `AVCodecContext` through a dedicated guard because the
  wrapper's `Context::wrap(ptr, Some(()))` disables automatic context free.
  The guard calls `av_mediacodec_default_free()` before
  `avcodec_free_context()`, including decoder-open failure paths.
- Frees an unattached helper allocation with `av_free()` when helper
  initialization fails. Successful initialization transfers helper cleanup
  to FFmpeg's `av_mediacodec_default_free()`.
- Uses the existing packet feed loop, verifies the output pixel format is
  `AV_PIX_FMT_MEDIACODEC`, reads the opaque output token from
  `AVFrame::data[3]`, and calls `av_mediacodec_release_buffer(token, 1)`
  exactly once to render it to the Surface.
- Returns only a generation plus presentation timestamp. It does not copy
  opaque output memory into a CPU Frame or send the frame through libavfilter.
- Seek flushes the codec, clears a refused packet, and advances the generation
  before seeking so late ImageReader callbacks can be rejected.

This is a compiling-source target, not a complete playback integration.
Kotlin does not yet own an ImageReader for this source, callbacks are not yet
paired with the returned timestamps in runtime code, and no AHardwareBuffer
is imported or sampled by WGPU. The Surface decoder has not been exercised
on a physical Android device.

The Android HAL workflow now builds the project's own FFmpeg 8.1 static
libraries with `--enable-jni --enable-mediacodec` and cross-compiles
`concat-media` against that exact Android prefix. This closes the previous
validation gap where the workflow compiled only `concat-render` and never
compiled the FFmpeg-dependent crate for Android.

## Rust decoder integration boundary (source audit)

The repository lockfile resolves both `ffmpeg-the-third` and
`ffmpeg-sys-the-third` to `6.0.0+ffmpeg-9.0`. The suffix denotes the
maximum supported FFmpeg version, not a requirement to link FFmpeg 9.0;
the crate release supports FFmpeg 5.1 through 9.0, including the project's
FFmpeg 8.1 build. The Android build selects the actual native headers and archives separately.
The Android HAL workflow now builds FFmpeg 8.1 with JNI and MediaCodec enabled,
then compiles concat-media against that exact prefix. The new Surface source
uses narrow declarations matching the FFmpeg 8.1 public mediacodec.h ABI.

The current `concat-media::feed::Codec` abstraction returns
`ffmpeg::util::frame::video::Video`, and `feed::next_frame` drives the
same send/receive contract for CPU video and audio. `Decoder::next_source`
then treats each video frame as pixel-bearing input to timestamp handling
and the filtergraph. Its software fallback also reopens the same CPU
decoder contract. A surface decoder cannot safely be inserted into this
path: an `AV_PIX_FMT_MEDIACODEC` frame is an opaque output-buffer token,
not a CPU image, and its explicit render/release must occur before frame
unref.

**Implementation decision:** the separate opt-in source is implemented in
`decode::surface::SurfaceDecoder`; it returns a timestamp and generation,
not `concat_core::frame::Frame`. It reuses the existing tested packet feed
loop without changing CPU decoder semantics. ImageReader timestamp pairing
and stale-generation rejection remain the responsibility of the Kotlin
owner, which is not implemented yet. The CPU `FrameSource` and
`SeekableSource` contracts remain unchanged.

The surface source must own the opened FFmpeg codec context for the full
lifetime of the MediaCodec helper context. Its cleanup order is:
stop receiving new packets; release or invalidate outstanding output
buffers; call `av_mediacodec_default_free()` while the codec context is
still alive; then drop the opened decoder/context; finally allow the
Kotlin-owned Surface/ImageReader to close. Every open failure after
MediaCodec initialization must run the same cleanup path. A seek or
software fallback must invalidate the prior surface generation so that
late ImageReader callbacks cannot be mistaken for frames from the new
position.

The existing generic `feed::next_frame` loop can drive the surface decoder
without changing its CPU implementations: its codec trait already abstracts
the output frame type, and the MediaCodec wrapper is still a
`decoder::Video`. Existing tests cover packet retention on EAGAIN and EOF
draining. The Surface source adds explicit render release and generation
invalidation; dedicated failure-injection tests for those new paths remain
outstanding.

**Current gate:** the native P0 Surface decoder source is present, but its
Android cross-compile is still pending and it has not been run on a device.
Remaining work:
- confirm the new module compiles against the actual Android FFmpeg 8.1
  archives and the pinned wrapper;
- add failure-injection tests for helper init/open cleanup and exactly-once
  output release;
- implement the Kotlin ImageReader owner and JNI session bridge;
- pair rendered output timestamps with ImageReader callbacks by generation;
- verify start/stop/seek and decoder teardown on physical Android hardware.

This is not yet a complete Surface playback path or a zero-copy compositor.

## Pinned Rust wrapper raw-pointer and failure-path audit

The pinned wrapper exposes the raw access needed for a narrowly scoped
implementation without recreating FFmpeg structure layouts:

- `codec::Context::as_mut_ptr()` exposes its `AVCodecContext *` before
  opening the decoder.
- `util::frame::video::Video` dereferences to `Frame`, whose
  `as_mut_ptr()` exposes the received `AVFrame *`.
- The sys binding's `AVFrame` definition can be used to read
  `data[3]`; do not use `Video::data(3)` for this token, because that
  method represents a byte-plane slice and the MediaCodec buffer is not a
  byte plane.

The wrapper's ownership behaviour creates a non-obvious failure edge:
`Context::decoder().open_as(...)` consumes the context. If opening fails,
the consumed wrapper is dropped inside the call. A MediaCodec helper
initialized on that context must therefore be freed before that context is
freed, including on the open-error path. A guard created only after
`open_as()` returns cannot meet this requirement.

The pinned wrapper's `Context::wrap(raw, owner)` API needs a precise
interpretation: in the resolved source, `owner` is `Option<()>`, not a
user-defined owner object. `None` makes `Context::drop` call
`avcodec_free_context()`; `Some(())` suppresses that automatic free.
It therefore cannot itself hold a custom RAII owner. The implemented design uses an outer `SurfaceCodecContext` guard that owns
the raw `AVCodecContext *`, while the wrapper is constructed around the
same pointer with `Context::wrap(raw, Some(()))`. The decoder wrapper is
declared before the guard so it drops first; the guard then calls helper
cleanup and `avcodec_free_context()` in that order. FFmpeg 8.1 has no
public `avcodec_close()`; context free performs the internal codec close. On an open error, the consumed
non-owning wrapper drops without freeing the raw context, leaving the guard
able to perform the same cleanup sequence. Construction extracts the raw
pointer from the initial Context, forgets that owning wrapper, and creates
exactly one non-freeing wrapper. The Android compile and failure-injection
tests are still pending; no wrapper-private fields are copied or transmuted.

For each received surface frame, obtain the `AVFrame *` through the
wrapper's raw accessor, validate that the format is the expected
MediaCodec format, read the opaque `data[3]` token only while the frame
is alive, and invoke FFmpeg's release function exactly once. Never use
the wrapper's CPU-plane slice APIs on this frame. After render submission,
the ImageReader callback must identify the matching presentation timestamp
and decoder generation; the MediaCodec token itself is not a stable image
identifier.

References for the wrapper API:
- https://docs.rs/ffmpeg-the-third/latest/ffmpeg_the_third/codec/context/struct.Context.html
- https://docs.rs/ffmpeg-the-third/latest/ffmpeg_the_third/util/frame/video/struct.Video.html
- https://docs.rs/ffmpeg-the-third/latest/ffmpeg_the_third/util/frame/struct.Frame.html

**Implementation gate:** do not initialize the MediaCodec helper in the
existing `Decoder::open_codec()` until the owning-context design has been
implemented and tested on Android. A failure-path leak or use-after-free
here would be a native crash, not a recoverable software-decoder fallback.

## FFmpeg 8.1 MediaCodec helper failure semantics (source-level audit)

The FFmpeg 8.1 implementation adds two cleanup requirements beyond the
header-level contract:

- `av_mediacodec_alloc_context()` allocates the helper with
  `av_mallocz()`.
- `av_mediacodec_default_init()` sets
  `avctx->hwaccel_context = ctx` only after it obtains a valid JNI
  environment and successfully creates the Surface global reference.
  If either operation fails, the caller's allocated helper is not attached
  to `hwaccel_context`; calling `av_mediacodec_default_free(avctx)`
  therefore cannot reclaim that allocation. The failed-init path must
  release the uninstalled helper with FFmpeg's matching allocator
  (`av_free()`), and must not call `default_free()` as if initialization
  had succeeded.
- `av_mediacodec_default_free()` obtains a JNI environment before deleting
  the Surface global reference and freeing `hwaccel_context`. If it cannot
  obtain that environment, the implementation returns without releasing
  either. The owner must therefore execute cleanup on a thread for which
  FFmpeg can obtain/attach a JNI environment and treat cleanup failure as a
  native-resource leak/fatal lifecycle error, not as successful teardown.
- `av_mediacodec_release_buffer()` returns an error for a buffer already
  released or invalidated by codec flush. A flush can invalidate a token
  before the consumer attempts to render it; the caller must handle that
  error and must never retry the same token as though it were still owned.

Consequently, the ownership state must distinguish at least
`Allocated`, `Initialized`, and `Freed`. Only `Initialized` calls
`av_mediacodec_default_free()`; `Allocated` on init failure is released
with `av_free()`. A boolean that is set before checking the init return
value is insufficient.

This behaviour was checked against FFmpeg 8.1's implementation, not inferred
only from the public header:
- https://ffmpeg.org/doxygen/8.1/mediacodec_8c_source.html
- https://ffmpeg.org/doxygen/8.1/mediacodec_8h_source.html
- https://ffmpeg.org/doxygen/8.1/mediacodecdec_common_8c_source.html


## Wrapper ownership decision — clarified

A follow-up inspection of the pinned wrapper's current source clarified
that `Context::wrap` does not accept an arbitrary owner object. Its
internal owner marker is `Option<()>`; the only supported ownership
switch is whether the wrapper frees the codec context on drop:

- `Context::wrap(raw, None)`: wrapper frees the raw context.
- `Context::wrap(raw, Some(()))`: wrapper does not free the raw context.

This is still sufficient to design a separate outer owner, but not to
embed that owner inside the wrapper. The intended ownership graph for a
future isolated Surface decoder is:

```text
SurfaceCodecOwner
  ├── raw AVCodecContext*
  ├── MediaCodec helper state: Allocated / Initialized / Freed
  └── Option<decoder::Video> (non-freeing Context wrapper)
```

Its explicit teardown order must be:

1. Stop packet submission and drain or invalidate outstanding MediaCodec
   output tokens.
2. Drop the opened `decoder::Video` wrapper. Its internal Context uses
   `Some(())`, so this must not free the raw codec context.
3. If helper state is `Initialized`, call
   `av_mediacodec_default_free(raw_context)` while the context is alive.
   If initialization failed while state is only `Allocated`, release the
   unattached helper with `av_free()` instead.
4. Call `avcodec_free_context()` exactly once.
5. Mark the owner as `Freed`.

The same outer owner remains alive across `open_as()`. Since that call
consumes the non-freeing wrapper, both success and failure leave raw
context destruction under the outer owner's control. On failure, the
temporary decoder wrapper can be dropped safely before the outer owner
cleans up. On success, the owner stores the opened decoder and controls
its drop order.

This remains a design candidate, not implemented code. Before accepting
it, prove the pointer transfer cannot double-free or leak, verify the
exact `Context::wrap` signature in the locked crate source, and add
failure-injection tests for allocation, helper initialization, codec
open, frame receive, flush, and normal teardown. JNI cleanup must also
run on a thread where FFmpeg can obtain a valid JNI environment. No
Android build or runtime test has yet established that condition.

## FFmpeg 8.1 named decoder Surface acceptance (source audit)

The FFmpeg 8.1 MediaCodec decoder's output-format setup explicitly reads
`AVCodecContext.hwaccel_context` as an `AVMediaCodecContext *`. When
`ff_get_format()` selects `AV_PIX_FMT_MEDIACODEC`, the decoder first
checks for an `AVHWDeviceContext` of type MediaCodec and its device
Surface; if none is available, it falls back to the caller-supplied
`hwaccel_context->surface`. It then takes its own MediaCodec Surface
reference. This confirms that the public
`av_mediacodec_default_init(avctx, helper, surface)` route is consumed
by the named MediaCodec decoder path; it is not merely an API intended for
a different decoder class.

The FFmpeg 8.1 source audit supports this sequence:

1. Allocate the `AVCodecContext` and copy stream parameters.
2. Allocate `AVMediaCodecContext`.
3. Call `av_mediacodec_default_init()` before `avcodec_open2()`.
4. Open the named decoder (e.g. `h264_mediacodec`).
5. During decoder format negotiation, MediaCodec sees the caller-provided
   Surface through `hwaccel_context` and selects
   `AV_PIX_FMT_MEDIACODEC`.

This establishes source-level compatibility, not device-level success.
The exact FFmpeg 8.1 decoder build must still include the required
MediaCodec decoder and JNI support, and Android runtime tests must verify
that the chosen codec accepts the Surface and emits frames.

Source references:
- https://www.ffmpeg.org/doxygen/8.1/mediacodecdec__common_8c_source.html
- https://ffmpeg.org/doxygen/8.1/mediacodecdec_8c_source.html
- https://ffmpeg.org/doxygen/8.1/mediacodec_8c_source.html

## Kotlin ImageReader and JNI Surface bridge contract

The current Android bridge does not accept a `Surface`: `NativeContext.init(Context)`
only stores the application context for `ndk-context`. `JNI_OnLoad` registers
the Java VM with FFmpeg, but that is not a Surface transport mechanism.
Do not overload the application-context initializer with decoder state.

The first Surface prototype needs a separate, explicit bridge whose contract
is tied to one decoder generation:

- Kotlin creates and strongly retains an `ImageReader` for the complete
  decoder session. Retaining only `ImageReader.surface` is insufficient:
  Android documents the returned Surface as a weak reference to its parent
  reader.
- Create the reader with `ImageFormat.PRIVATE`,
  `HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE`, and a small bounded `maxImages`.
  The five-argument `ImageReader.newInstance(width, height, format,
  maxImages, usage)` overload is API 29, matching this app's minSdk.
- `PRIVATE` images intentionally expose no CPU planes. The consumer must
  use `Image.hardwareBuffer` / the NDK HardwareBuffer path, not `getPlanes()`.
- `acquireLatestImage()` needs `maxImages >= 2` to discard stale queued
  frames effectively. The total acquired-but-not-closed images must remain
  below the reader limit; the GPU consumer owns each acquired Image until
  its completion fence signals.
- A native open call must receive the Surface while its JNI reference is
  valid. `av_mediacodec_default_init()` creates FFmpeg's own global Surface
  reference; avoid an unnecessary second long-lived global reference.
- Teardown order is strict: stop packet submission; stop/drain the decoder
  and release FFmpeg's Surface reference; wait for GPU use of outstanding
  Images/AHardwareBuffers to finish; close acquired Images; then close the
  ImageReader and its Surface.
- Each acquired Image must be associated with a decoder generation and
  presentation timestamp. A late callback from a closed generation is
  discarded, never matched to a new seek position by timestamp alone.

Implementation boundary: add the Kotlin ImageReader owner and native Surface
open/close bridge together with the dedicated Surface decoder owner. Do not
add a standalone ImageReader class that no decoder can consume, or a
JNI-global-reference registry with no deterministic release path. The
Surface bridge should remain opt-in and leave the existing UniFFI CPU-frame
API untouched.

Android reference: https://developer.android.com/reference/android/media/ImageReader

## wgpu 30.0.1 interop audit

The repository lockfile pins `wgpu`, `wgpu-core`, `wgpu-hal`, and
`wgpu-types` to 30.0.1. `concat-render` declares only the high-level
`wgpu` dependency; it does not currently declare direct `wgpu-hal` or
`wgpu-core` dependencies.

Confirmed compositor integration points:

- `WgpuCompositor::with_device(device, queue)` accepts an already-opened
  device and queue, then builds the existing compositor pipelines on them.
- The normal Android Vulkan path in `WgpuCompositor::on_backends()` currently
  calls `adapter.request_device()` with only `PIPELINE_CACHE` (on non-CPU
  Vulkan adapters). It does not add
  `VK_ANDROID_external_memory_android_hardware_buffer` or import AHB.
- wgpu 30.0.1 exposes HAL interop methods only when its `wgpu_core` feature
  is compiled: adapter/device `as_hal`, `Adapter::create_device_from_hal`,
  and `Device::create_texture_from_hal`.
- `wgpu_hal::vulkan::Adapter::open_with_callback()` allows supported Vulkan
  device extensions to be appended to the device-create extension list.
  The callback must not remove features or enable unsupported capabilities.
- `wgpu_hal::vulkan::Device::texture_from_raw()` wraps an existing Vulkan
  image. For AHB memory, the wrapper must use external-memory ownership
  semantics and must not destroy an image or allocation still used by the
  decoder or GPU.
- `wgpu::Device::create_texture_from_hal()` in upstream wgpu 30.0.1 takes
  exactly three arguments after `self`: the HAL texture, descriptor, and
  `TextureUses` initial state. There is no `cleared` argument in this
  release. The initial state must match the real Vulkan image layout at
  wrap time; the caller must separately guarantee that the decoder has
  produced defined content before the texture is sampled.

Consequent integration direction: for Android Vulkan only, construct the
wgpu HAL device with the AHB extension enabled, adopt that exact HAL device
into wgpu-core, then pass its `wgpu::Device` and `Queue` to
`WgpuCompositor::with_device`. Import decoder AHardwareBuffers as Vulkan
images on that same device and wrap each image into a wgpu texture. Keep
the existing `request_device()` route for GLES, unsupported Vulkan devices,
and safe-mode fallback.

Important unresolved blocker: `AIMAGE_FORMAT_PRIVATE` / Android external
formats may require `VkExternalFormatANDROID` and a sampler with
`VkSamplerYcbcrConversion`. The current compositor's ordinary WGSL
`texture_2d<f32>` plus generic filtering sampler does not prove that an
external-format image can be sampled correctly. The prototype must first
establish whether the target device exposes a concrete Vulkan format for
the AHB or requires YCbCr conversion, then implement and test a compatible
sampling path (or a GPU resolve into a normal sampled image). Do not treat
successful AHB import as proof that the pixels can be sampled.

Another boundary: `wgpu::Device::create_texture_from_hal` requires the
wrapped HAL texture to belong to that same wgpu device. Creating a second
Vulkan device for MediaCodec/AHB and importing its image into the compositor
device is not valid unless a separately verified external-memory sharing
and semaphore path is implemented. The first prototype must avoid two
independent logical devices.

References: wgpu 30.0.1 `Adapter::create_device_from_hal` and
`Device::create_texture_from_hal` API documentation; wgpu-hal Vulkan
`Adapter::open_with_callback` and `Device::texture_from_raw` API
documentation. These are API/source audits, not a compiled integration.
### wgpu 30.0.1 API and ownership details

The `wgpu` crate's `wgpu_core` feature alias is enabled when at least one
native backend is compiled. The Android Vulkan build therefore has the
feature-gated HAL interop surface available, subject to the project's
actual target feature selection at compile time. Keep a compile-time
probe in the implementation rather than assuming host-target availability.

`wgpu_hal::vulkan::Device::texture_from_raw()` ownership rules are precise:

- `TextureMemory::External` means wgpu-hal does not take ownership of the
  backing Vulkan memory. The imported `VkDeviceMemory` must stay valid until
  the supplied drop callback runs.
- The Vulkan `VkImage` is a separate lifetime: with `drop_callback=None`,
  wgpu-hal owns/destroys the image; with a callback, the image must remain
  valid until that callback. AHB release, image destruction, and memory
  freeing therefore cannot be collapsed into one generic `Drop` without
  recording which resource each callback owns.
- A Vulkan allocation imported from an AHardwareBuffer obtains the Android
  buffer reference on successful `vkAllocateMemory`; freeing that Vulkan
  memory releases that import reference. The acquired Java `Image` still
  must not be closed while the decoder/GPU ownership contract requires it.

Recommended proof-of-concept sequence, before adding the path to playback:

1. Build an Android-only module with direct, exact-version `wgpu-hal`
   dependency (30.0.1) and the minimum Vulkan bindings required for AHB
   import. Keep the module behind `cfg(target_os = "android")`.
2. Create the wgpu Vulkan instance/adapter through the same wgpu instance
   that will own the compositor device; use HAL adapter `open_with_callback`
   to enable the AHB external-memory extension only when advertised.
3. Adopt that HAL device through wgpu's `create_device_from_hal`, and
   construct `WgpuCompositor::with_device` from the resulting device/queue.
4. Import one AHardwareBuffer into a Vulkan image on that exact device;
   wrap it with `texture_from_raw` and then `create_texture_from_hal`.
5. First prove a known RGBA-compatible AHB can be sampled and copied into a
   normal wgpu texture. Only then test `PRIVATE` decoder output and its
   external-format / YCbCr requirements.
6. Validate image layout transitions, queue-family ownership, producer
   completion fence, wgpu submission completion, Image close, and teardown
   under repeated seek/flush/decoder reopen cycles.

Do not make the normal compositor use this custom device until the
proof-of-concept can pass on a physical Android Vulkan device and still
falls back to the current GLES/Vulkan request-device paths when the AHB
extension or format support is absent.
### Correction and exact public wgpu 30.0.1 bridge

The HAL-to-wgpu device adoption path is public on the high-level `wgpu`
API when its `wgpu_core` cfg is enabled:

1. Request a Vulkan `wgpu::Adapter` from the intended `wgpu::Instance`.
2. Borrow its HAL adapter with `unsafe { adapter.as_hal::<wgpu_hal::api::Vulkan>() }`.
3. Call the HAL Vulkan adapter's `open_with_callback(...)`, appending
   `VK_ANDROID_external_memory_android_hardware_buffer` to the extension
   vector only if the physical device advertises it. Keep the callback
   from changing features/capabilities selected by wgpu.
4. Pass that `wgpu_hal::OpenDevice<Vulkan>` to
   `unsafe { adapter.create_device_from_hal(open_device, &descriptor) }`.
5. Pass the resulting device and queue to
   `WgpuCompositor::with_device(device, queue)`.

This is preferable to opening an independent Vulkan device. The HAL adapter
must originate from the exact wgpu adapter used in step 1; the API safety
contract enforces that relationship. The wgpu crate's native backend build
must expose the `wgpu_core`-gated methods; verify this with an Android
compile probe before designing around them.

Important limitation on imported decoder images: `texture_from_raw()` takes
a normal wgpu `TextureDescriptor`, including a concrete `TextureFormat`.
An Android external-format AHB may instead require Vulkan's
`VkExternalFormatANDROID` with `VkFormat=VK_FORMAT_UNDEFINED` and a
`VkSamplerYcbcrConversion`. A normal wgpu texture descriptor and generic
WGSL filtering sampler do not express that external-format conversion.
Therefore the first robust route for PRIVATE/YUV decoder output is likely:

- import the AHB into a Vulkan image on the compositor's wgpu HAL device;
- sample it in a small native Vulkan conversion pass using the required
  YCbCr conversion and explicit producer/consumer synchronization;
- write/resolve into an ordinary concrete-format image (e.g. RGBA8 or
  RGBA16F) created on that same Vulkan device;
- wrap only that ordinary image with `texture_from_raw()` and
  `create_texture_from_hal()`, then let the existing WGPU compositor
  sample it through its standard `texture_2d<f32>` path.

This conversion is still GPU-to-GPU and avoids CPU pixel readback, but it
is not a direct WGPU sample of the decoder's external-format image. Keep
the distinction explicit in performance claims. A direct WGPU import is
only acceptable if a device returns a concrete Vulkan format and the
texture's sampling semantics are proven compatible.

Additional risk: the `wgpu_hal` raw-texture drop callback protects the
VkImage and external memory lifetimes, but it does not automatically
represent Android `AImage` ownership, decoder release, or acquire/release
fences. Those remain explicit session-level owners and synchronization
objects. Never release the decoder image solely because the WGPU texture
wrapper was created.

#### AHardwareBuffer import: verified Vulkan ownership contract

The Vulkan import must be implemented as a transaction. Do not publish a
WGPU texture until every Vulkan object, ownership transfer, and descriptor
has been validated.

1. **Keep the producer image alive while querying and importing it.** Obtain
   the `AHardwareBuffer *` from the acquired `AImage`. The pointer is
   borrowed from the image; it is not an independently owned reference.
   Keep the `AImage` alive throughout the import attempt. If a buffer must
   outlive the image independently, take an explicit
   `AHardwareBuffer_acquire()` reference and pair it with exactly one
   `AHardwareBuffer_release()`.
2. **Query the real allocation and format.** Load
   `ash::android::external_memory_android_hardware_buffer::Device` from
   the same Vulkan device. Call
   `get_android_hardware_buffer_properties()` with
   `AndroidHardwareBufferPropertiesANDROID`, chaining
   `AndroidHardwareBufferFormatPropertiesANDROID` through `p_next`.
   Use the returned `allocation_size`, `memory_type_bits`,
   `format`, `external_format`, `format_features`, and suggested
   YCbCr model/range/chroma offsets. Do not infer format or plane layout
   from the decoder codec or nominal pixel format.
3. **Choose the image creation path from the query result.** If
   `external_format != 0`, create the imported image with
   `VK_FORMAT_UNDEFINED` and chain `VkExternalFormatANDROID` carrying
   that exact external format. The image needs a compatible YCbCr
   conversion/sampler, or a Vulkan resolve into a concrete-format image.
   If the returned Vulkan format is concrete, still validate the
   advertised format features and image usage before creating the image.
   Never reinterpret an external-format image as RGBA merely by setting
   the WGPU descriptor to an RGBA format.
4. **Create an importable image and dedicated allocation.** The image
   creation chain must declare
   `VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID`
   through `VkExternalMemoryImageCreateInfo`. Allocate exactly the
   queried `allocation_size`, choose a memory type allowed by
   `memory_type_bits`, and chain both
   `VkImportAndroidHardwareBufferInfoANDROID` and
   `VkMemoryDedicatedAllocateInfo` naming the imported image. Bind the
   resulting `VkDeviceMemory` to that image. The import allocation is
   dedicated; do not route it through wgpu-hal's general-purpose allocator.
5. **Make failure cleanup transactional.** Before successful
   `vkAllocateMemory`, the caller retains the buffer reference and must
   unwind any created image and explicit AHB acquire. On successful
   AHB-memory import, Vulkan holds its own AHB reference until the imported
   `VkDeviceMemory` is freed. If image binding or later wrapping fails,
   destroy the image, free the imported memory, and release only the
   caller-owned AHB reference. Every partially created Vulkan handle must
   have one clearly assigned owner.
6. **Transfer queue ownership and synchronize both directions.** The
   producer/consumer boundary must use the Android foreign queue-family
   ownership rules, explicit acquire/release synchronization, and a
   documented layout transition. Do not assume that AImage acquisition,
   a Vulkan queue submission, or WGPU command submission alone implies
   producer completion. The release fence/ownership handoff must be
   complete before returning the image to the decoder or reader.
7. **Wrap only a WGPU-compatible image.** The
   `wgpu_hal::vulkan::Device::texture_from_raw()` contract says
   `TextureMemory::External` means HAL does not own the backing memory;
   the allocation must remain valid until the supplied drop callback.
   Supplying a callback also means HAL does not destroy the VkImage.
   Therefore the callback must own the exact image and imported
   `VkDeviceMemory` cleanup, and must run while the Vulkan device is
   still valid. Use `create_texture_from_hal()` on the same WGPU device
   and provide a descriptor whose format, dimensions, usage, and sample
   count exactly match the raw image. Its `initial_state` must match the
   actual Vulkan layout/usage at the moment of wrapping.
8. **Keep decoder-image lifetime separate from texture lifetime.** The
   WGPU drop callback is not a decoder release callback. Retain the
   `AImage`/AHB frame owner until all GPU work that samples or resolves
   the imported image has completed and the producer-facing release
   synchronization has been submitted. Only then may the image be
   released/requeued. A frame may not be recycled while an in-flight
   command buffer still references it.

Ash 0.38 exposes the AHB query as
`ash::android::external_memory_android_hardware_buffer::Device::get_android_hardware_buffer_properties()`.
Its format-properties structure is chained onto
`AndroidHardwareBufferPropertiesANDROID`; the AHB import structure is
chained onto `MemoryAllocateInfo`, not `ImageCreateInfo`. This is an
important distinction when implementing the builder chains.

The metadata-query helper now returns the queried allocation and format
properties, and a pure classifier selects either a concrete Vulkan sampling
path or an external-format YCbCr path. It rejects buffers without the
sampled-image feature, rejects an undefined concrete format, and rejects
inconsistent metadata where a non-zero external format is paired with a
concrete Vulkan format (Vulkan requires `VK_FORMAT_UNDEFINED` in that case).
Five unit tests cover concrete format selection, external-format selection,
the metadata-consistency guard, and both sampling/format rejection cases.
The Android CI check compiles these tests with `cargo check --tests`; it
does not execute them on an Android device.

#### Android producer bridge decision

For the first decoder-surface prototype, prefer the Android framework
`ImageReader` API over introducing a second native AImageReader owner inside
Rust:

- Construct `ImageReader.newInstance(width, height, ImageFormat.PRIVATE,
  maxImages, HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE)` on API 29+ (the app's
  current `minSdk` is 29), and pass its `Surface` to the MediaCodec decoder.
  The usage overload is important: the reader must be created for GPU sampling,
  not CPU-readable YUV access.
- On image arrival, acquire an `Image`, obtain its `HardwareBuffer`, and
  bridge that Java object to native code with
  `AHardwareBuffer_fromHardwareBuffer(JNIEnv*, jobject)`. Do not extract
  or copy pixel planes.
- The Java `Image` must remain open while native Vulkan work can reference its
  AHardwareBuffer. Retain a strong Java reference (or a dedicated frame-owner
  object) across the JNI boundary; close the Image only after the GPU completion
  fence and decoder/reader release contract have both been satisfied.
- Do not keep only the raw `AHardwareBuffer *`: it is borrowed from the Java
  HardwareBuffer/Image ownership chain. If native code needs an independent
  lifetime, explicitly acquire the AHardwareBuffer reference and release it
  exactly once.
- Keep image acquisition bounded. A held Image consumes one of the reader's
  `maxImages` slots. A pool must cap in-flight GPU frames and return/close
  images promptly; otherwise the producer stalls with max-images exhaustion.
  The first prototype should use a small bounded in-flight count and explicit
  backpressure, not an unbounded queue.
- Preserve frame timestamps at the producer boundary. Record the Image
  timestamp alongside the decoder PTS and define the mapping before adding
  playback scheduling; do not assume the Image arrival callback itself is a
  presentation timestamp.

This is a design choice, not implemented code. It avoids splitting ImageReader
ownership between Kotlin and Rust while retaining the Java Image as the clear
lease object. The JNI/native API should accept a frame-owner object, not a bare
pointer, so the lifetime invariant can be enforced by the session.

**Implementation gate:** first add an Android-only metadata-query probe and
a CPU-testable ownership-state model. Do not add the Vulkan image import
or WGPU texture wrapper until a physical device has demonstrated the
bootstrap path and the AImage producer/consumer synchronization contract
is known. The safe interim output remains the existing CPU frame path.
### Exact dependency and HAL-device bootstrap audit (wgpu 30.0.1)

Workspace facts checked against `src/Cargo.toml`, `src/Cargo.lock`, and
the crate manifests:

- `wgpu` resolves to exactly 30.0.1; `wgpu-hal`, `wgpu-core`, and
  `wgpu-types` also resolve to 30.0.1.
- `ash` resolves to `0.38.0+1.3.281` through the workspace lockfile
  and is now declared directly by `concat-render` under
  `[target.'cfg(target_os = "android")'.dependencies]`. This avoids
  relying on a transitive dependency while keeping ash out of non-Android
  target dependency graphs.
- `concat-render` re-exports `wgpu` as `concat_render::wgpu`.
- The workspace declares `wgpu = "30"` without disabling default
  features. On native targets wgpu includes `wgpu-core` and `wgpu-hal`;
  wgpu re-exports HAL as `wgpu::hal` behind `cfg(wgpu_core)`. Vulkan is
  enabled by the default `vulkan` backend feature. The Android ARM64
  cross-target compile has confirmed that this HAL path is available for
  the current pinned dependency set.
- A direct `wgpu-hal` dependency is not needed just to name the re-exported
  HAL types. `ash` is the direct dependency required for raw Vulkan
  extension enumeration and AHB import calls.

The 30.0.1 `open_with_callback` signature includes all four arguments:
`features`, `limits`, `memory_hints`, and `callback`. The public bridge
shape is therefore:

```rust,ignore
let hal_adapter = unsafe {
    adapter.as_hal::<wgpu::hal::api::Vulkan>()
}?;

let physical_device = hal_adapter.raw_physical_device();
let raw_instance = hal_adapter.shared_instance().raw_instance();
let api_version = hal_adapter.physical_device_capabilities().properties().api_version;
if api_version < ash::vk::API_VERSION_1_1 {
    return None;
}
let advertised = unsafe {
    raw_instance.enumerate_device_extension_properties(physical_device)
}.ok()?;

let supports = |wanted: &std::ffi::CStr| {
    advertised.iter().any(|property| {
        let name = unsafe { std::ffi::CStr::from_ptr(property.extension_name.as_ptr()) };
        name == wanted
    })
};
let ahb = ash::android::external_memory_android_hardware_buffer::NAME;
let foreign = ash::ext::queue_family_foreign::NAME;
if !supports(ahb) || !supports(foreign) {
    return None;
}

let hal_device = unsafe {
    hal_adapter.open_with_callback(
        descriptor.required_features,
        &descriptor.required_limits,
        &descriptor.memory_hints,
        Some(Box::new(|args| {
            for extension in [
                ash::android::external_memory_android_hardware_buffer::NAME,
                ash::ext::queue_family_foreign::NAME,
            ] {
                if !args.extensions.contains(&extension) {
                    args.extensions.push(extension);
                }
            }
        })),
    )
}.ok()?;
let (device, queue) = unsafe {
    adapter.create_device_from_hal(hal_device, descriptor)
}.ok()?;

let (device, queue) = unsafe {
    adapter.create_device_from_hal(hal_device, &device_descriptor)
}.map_err(InteropError::AdoptHalDevice)?;
```

This is a shape-level reference, not compiled code. The implementation deduplicates both extension names, preserves the
descriptor's required features/limits/memory hints, and checks the enabled
extension list on the HAL device before adoption. The physical-device
extension check is performed against the exact adapter used for the HAL
open. Never enable the extension based only on the Android API level or
the presence of Vulkan.

The existing compositor already has the injection seam needed for this probe:
`WgpuCompositor::on_backends()` owns the selected `wgpu::Adapter`, computes
`required_features`, and currently calls `adapter.request_device()`. The
Android Vulkan branch can attempt the HAL open/adoption immediately before
that call, then fall back to the existing `request_device()` path if the
extension is absent or HAL adoption fails. After either path, reuse the
existing `work_format(&adapter)` result and `drawing_in(device, queue, work)`
constructor. Do not route this through public `with_device()` for this branch:
that helper unconditionally selects `WORK`, while `drawing_in()` preserves
the adapter-specific `WORK_FALLBACK` decision. No compositor-wide constructor
refactor is needed for the bootstrap probe.

Relevant public API contracts:

- `Adapter::as_hal` and `Adapter::create_device_from_hal` are unsafe and
  available only with `wgpu_core`; the adopted HAL device must originate
  from that adapter and its requested features must be supported.
- `open_with_callback` may add supported extensions but must not remove
  wgpu's extensions/features or request unsupported capabilities.
- `InstanceShared::raw_instance()` and `Adapter::raw_physical_device()`
  expose the exact Vulkan handles needed for the extension query.
- The AHB extension's Vulkan 1.1 dependency path also requires
  `VK_EXT_queue_family_foreign`; ash 0.38 exposes its name as
  `ash::ext::queue_family_foreign::NAME`. This probe deliberately rejects
  Vulkan 1.0 devices rather than partially enabling the alternate KHR
  dependency path.
- The AHB extension constant is in ash 0.38's
  `ash::android::external_memory_android_hardware_buffer` module.

The Android-only HAL bootstrap probe is now implemented in
`src/crates/concat-render/src/android_vulkan.rs` and is called from
`WgpuCompositor::on_backends()` in `gpu.rs`. It:

- Inspects the exact WGPU-selected Vulkan adapter and its physical-device API
  version and extension list.
- Requires Vulkan 1.1 plus both AHB external-memory and foreign queue-family
  extensions for this initial probe.
- Opens the HAL device with those supported extensions, preserving the
  descriptor's required features, limits, and memory hints.
- Adopts the HAL device back into the same WGPU adapter.
- Falls back to the existing high-level `request_device()` path if any
  eligibility check, HAL open, or adoption step fails.

The direct Android-target `ash = "0.38"` dependency is declared in
`concat-render/Cargo.toml`; the existing lockfile's ash 0.38.0 package is
reused. The initial HAL probe and the follow-up enabled-extension verification have
both passed Android arm64 cross-compilation with NDK `29.0.14206865`.
The latest CI run is `50350069945` for commit
`477768dc13dcdc20a0c25c63ce300f2e0c0d4a30`; it includes the targeted
`rustfmt --check` and `cargo ndk -t arm64-v8a --platform 29 check --locked
-p concat-render`. The original probe's run is `50349155393`. The build
command used is:

```sh
cargo ndk -t arm64-v8a --platform 29 check --locked -p concat-render
```

The new module also passed its targeted `rustfmt --check`. The first
cross-compile exposed that wgpu-hal 30.0.1's
`PhysicalDeviceProperties` wrapper does not expose `api_version` directly;
the implementation now reads it from the raw Vulkan properties returned by
`properties().api_version`. The first passing CI run is recorded at `50349155393` for commit
`b07222e9eb9dbfdad63bf7d4aa843b9d6080f432`; the later extension-retention
check also passed in `50350069945`.

This probe does not create decoder surfaces, import AHardwareBuffers, or
change the CPU decode path. HAL adoption has not yet been exercised on a
physical Android device. The next gate is a device smoke test of HAL opening
and fallback behavior; only after that passes should image import and YCbCr
conversion be added.

#### Latest Android cross-compile validation

The AHB metadata-query and sampling-classifier prototype was checked again
after replacing the unavailable Ash 0.38
`ComponentMapping::IDENTITY` constant with an explicit four-channel
`ComponentMapping` whose swizzles are all `IDENTITY`.

- Workflow run: `50354358610`
- Commit: `d25625d270965774df0d8d86c018bca49b7963d6`
- Target: `aarch64-linux-android`, NDK `29.0.14206865`
- `rustfmt --check`: passed
- `cargo ndk -t arm64-v8a --platform 29 check --locked --tests -p concat-render`: passed

The compile reports expected dead-code warnings for the metadata-query
surface, because no producer currently calls it. The warnings are not
suppressed: the query and metadata fields remain deliberately staged until
the ImageReader lease and GPU synchronization owners are implemented. The
Android-target test code is compiled, not executed on an Android device.

This result validates Rust/API compatibility for the current Android target;
it does not validate Vulkan device creation, AHB import, queue-family
transitions, fences, YCbCr sampling, or WGPU wrapping on physical hardware.

#### CPU-testable producer-image lease model

A platform-independent, test-only reference state machine now describes the
minimum producer-image lifetime:

`Acquired -> Imported -> InFlight -> GpuComplete -> Released`

It permits early release only before GPU submission (for example, metadata
query or import failure). Once a GPU operation is in flight, release is
rejected until completion is observed. The model also rejects skipped stages
and reuse of an already released lease.

The model is intentionally not wired into a decoder session yet. It is a
CPU-only contract test to be used when the Kotlin ImageReader owner and
native frame-session implementation are introduced; it does not itself
provide runtime synchronization or prove a Vulkan fence has signalled.

The original six lease lifecycle tests ran successfully in Android HAL workflow
`50355540785` for commit
`7a7a20767e0743a59a5ee5e81bcd22069b5804dd`. The same workflow also
passed targeted Rust formatting and the Android ARM64 cross-compile with
`--tests`. This validates the reference model and compile compatibility;
it does not turn the test-only model into runtime enforcement or replace
the physical-device producer/fence validation.

The reference model now has fourteen CPU-only tests: seven lease-state tests (including the exhaustive transition matrix), four generation-gate tests, and three MediaCodec helper-ownership tests. The helper model distinguishes `Allocated`, `Initialized`, and `Freed`: failed initialization selects the unattached-allocation deallocator, successful initialization selects the FFmpeg helper cleanup, and repeated cleanup is rejected. These remain contract tests; no FFmpeg helper is allocated by this model.

The CPU-only reference model also includes a monotonic decoder-generation
gate. Advancing the generation models seek, flush, or fallback: callbacks
tagged with any prior generation are rejected, while callbacks from the
current generation remain eligible. Generation overflow fails closed rather
than wrapping and accidentally making an ancient callback current. These are
contract tests only; the production Kotlin/ImageReader session must carry the
generation on every callback and enforce the same comparison before handing
an image to native code.

## Surface PTS versus editor timeline PTS

The Rust surface decoder now exposes two timestamps in `SurfaceFrameInfo`:

- `surface_timestamp` is the decoded frame PTS converted through the stream time base, before subtracting the container's first-timestamp origin. This is the producer-clock value intended to correlate with the timestamp attached to the rendered Surface buffer and subsequently exposed by `Image.timestamp`.
- `timestamp` is the same PTS after subtracting the container origin. It is the editor-relative value for timeline scheduling and seek/playback alignment.

Do not match an ImageReader image against the editor-relative timestamp: media with a non-zero container start would be shifted. The Kotlin session must compare the Image timestamp in nanoseconds against the raw producer timestamp after a checked unit conversion, and must also require an exact current decoder generation. Callback arrival order is not a substitute for timestamp matching. If a decoded output has no PTS, it is not eligible for timestamp-based pairing; do not silently fall back to FIFO pairing.

This is an explicit API contract for the next Kotlin bridge step, not yet a physical-device validation result. The ImageReader/MediaCodec timestamp relationship, timestamp precision, and seek/flush callback behaviour still require a device smoke test before the AHardwareBuffer lease is allowed to enter Vulkan.
