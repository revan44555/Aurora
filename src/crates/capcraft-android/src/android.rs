// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer and Concat contributors
// SPDX-FileCopyrightText: 2026 CapCraft contributors

//! The Java VM and the app's context, for the parts of the engine that
//! reach Android's own services through them: the sound device (cpal opens
//! it through `ndk-context`).
//!
//! The Kotlin bindings load this library through JNA, which never calls
//! `JNI_OnLoad`; so the app also loads it once with `System.loadLibrary`
//! (which does) and then hands its context over through
//! `NativeContext.init`. FFmpeg's MediaCodec decoder has its own Java VM
//! registry, separate from `ndk-context`: register the VM here before any
//! decoder can be opened. The process keeps both pointers for its lifetime.
//!
//! The only unsafe code in the crate is here: the JNI entry points that hand
//! the Java VM and the app's context to the native libraries.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

use jni_sys::{JNI_VERSION_1_6, JNIEnv, JavaVM, jclass, jint, jobject};

static VM: AtomicPtr<JavaVM> = AtomicPtr::new(std::ptr::null_mut());

// FFmpeg's public libavcodec/jni.h API. The ffmpeg-sys-the-third bindings
// include avcodec.h but not jni.h, so declare this stable C ABI explicitly.
// Android's FFmpeg build enables JNI in src/scripts/ffmpeg-mobile.sh.
unsafe extern "C" {
    fn av_jni_set_java_vm(vm: *mut c_void, log_ctx: *mut c_void) -> i32;
}

/// Called by the system when `System.loadLibrary` loads this library: the
/// Java VM, registered both with FFmpeg and for
/// [`Java_io_github_artcraftandroid_capcraft_NativeContext_init`].
///
/// # Safety
///
/// The system passes a valid JavaVM pointer that lives as long as the
/// process.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn JNI_OnLoad(vm: *mut JavaVM, _reserved: *mut c_void) -> jint {
    if vm.is_null() {
        return -1;
    }
    // FFmpeg's MediaCodec JNI helpers call av_jni_get_java_vm() to attach
    // decoder threads. ndk-context initialization below does not populate
    // that separate FFmpeg registry. Register before returning from
    // JNI_OnLoad, before any decoder can be opened.
    // SAFETY: the VM is the live process VM supplied by Android; a null
    // log context is valid for this registration API.
    let registered = unsafe { av_jni_set_java_vm(vm.cast(), std::ptr::null_mut()) };
    if registered < 0 {
        return -1;
    }
    VM.store(vm, Ordering::Release);
    JNI_VERSION_1_6
}

/// `NativeContext.init(context)`: keeps a global reference to the app's
/// context and gives it, with the VM, to `ndk-context`. Later calls do
/// nothing.
///
/// # Safety
///
/// Called by the Java VM with a valid environment and a live context object.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_init(
    env: *mut JNIEnv,
    _class: jclass,
    context: jobject,
) {
    static DONE: std::sync::Once = std::sync::Once::new();
    let vm = VM.load(Ordering::Acquire);
    if vm.is_null() || env.is_null() || context.is_null() {
        log::warn!("android: no Java VM or context to hand to the engine");
        return;
    }
    DONE.call_once(|| {
        // SAFETY: `env` is the calling thread's environment, valid for this
        // call; the function table it points to is the VM's.
        let global = unsafe {
            match (**env).NewGlobalRef {
                Some(new_global_ref) => new_global_ref(env, context),
                None => std::ptr::null_mut(),
            }
        };
        if global.is_null() {
            log::warn!("android: could not keep the app's context");
            return;
        }
        // SAFETY: both pointers stay valid for the life of the process: the
        // VM is the process's, and the global reference is never deleted.
        unsafe { ndk_context::initialize_android_context(vm.cast(), global.cast()) };
        log::info!("android: context handed to the engine");
    });
}

 

/// Android NDK bridge for turning a framework HardwareBuffer into an owned
/// native AHardwareBuffer reference. The returned reference is independent of
/// the Java Image/HardwareBuffer object's lifetime and is released explicitly
/// by the matching JNI method.
#[link(name = "android")]
unsafe extern "C" {
    fn AHardwareBuffer_fromHardwareBuffer(
        env: *mut JNIEnv,
        hardware_buffer: jobject,
    ) -> *mut c_void;
    fn AHardwareBuffer_acquire(buffer: *mut c_void);
    fn AHardwareBuffer_release(buffer: *mut c_void);
}

/// Acquires one native AHardwareBuffer reference from a live Android
/// HardwareBuffer object. Returns an opaque pointer-sized handle, or zero.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceHardwareBufferAcquire(
    env: *mut JNIEnv,
    _class: jclass,
    hardware_buffer: jobject,
) -> jni_sys::jlong {
    if env.is_null() || hardware_buffer.is_null() {
        return 0;
    }
    // SAFETY: JNI supplies a live environment and local HardwareBuffer
    // reference for this call. The NDK conversion returns a borrowed native
    // reference, which is immediately promoted to an owned reference.
    let buffer = unsafe { AHardwareBuffer_fromHardwareBuffer(env, hardware_buffer) };
    if buffer.is_null() {
        return 0;
    }
    unsafe { AHardwareBuffer_acquire(buffer) };
    buffer as jni_sys::jlong
}

/// Releases exactly one reference returned by the matching acquire function.
/// Zero is accepted as a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceHardwareBufferRelease(
    _env: *mut JNIEnv,
    _class: jclass,
    handle: jni_sys::jlong,
) {
    if handle != 0 {
        // SAFETY: The handle is the opaque pointer returned by the matching
        // acquire function and represents one owned AHardwareBuffer reference.
        unsafe { AHardwareBuffer_release(handle as *mut c_void) };
    }
}

// The opt-in Surface decoder is exposed as a small JNI session API rather
// than through UniFFI: Android Surface is a framework object and must be
// passed as a live JNI reference. Kotlin serializes every operation for a
// handle on one dedicated executor; the opaque pointer never crosses threads
// and is closed before its ImageReader Surface is released.

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceOpen(
    env: *mut JNIEnv,
    _class: jclass,
    path: jni_sys::jbyteArray,
    surface: jobject,
) -> jni_sys::jlong {
    use std::path::Path;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    if env.is_null() || path.is_null() || surface.is_null() {
        return 0;
    }
    let get_length = unsafe { (**env).GetArrayLength };
    let get_region = unsafe { (**env).GetByteArrayRegion };
    let (Some(get_length), Some(get_region)) = (get_length, get_region) else {
        return 0;
    };
    let length = unsafe { get_length(env, path) };
    if length <= 0 || length > 32_768 {
        return 0;
    }
    let mut path_bytes = vec![0i8; length as usize];
    unsafe { get_region(env, path, 0, length, path_bytes.as_mut_ptr()) };
    let path_bytes = unsafe {
        std::slice::from_raw_parts(path_bytes.as_ptr().cast::<u8>(), path_bytes.len())
    };
    let Ok(path_text) = std::str::from_utf8(path_bytes) else {
        return 0;
    };
    let path_text = path_text.to_owned();

    let opened = catch_unwind(AssertUnwindSafe(|| {
        // FFmpeg takes its own global reference during successful init.
        unsafe {
            concat_media::decode::surface::SurfaceDecoder::open(
                Path::new(&path_text),
                surface.cast(),
            )
        }
    }));
    match opened {
        Ok(Ok(decoder)) => Box::into_raw(Box::new(decoder)) as jni_sys::jlong,
        Ok(Err(_)) | Err(_) => {
            log::warn!("surface decoder: open failed");
            0
        }
    }
}

/// Result layout: [1, generation, editor_pts_num, editor_pts_den,
/// surface_pts_num, surface_pts_den]. [0] means end of stream; [-1] means
/// error. A zero denominator means the timestamp was absent and must not be
/// FIFO-matched.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceNext(
    env: *mut JNIEnv,
    _class: jclass,
    handle: jni_sys::jlong,
) -> jni_sys::jlongArray {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    if env.is_null() || handle == 0 {
        return std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // Kotlin's session owns this Box and serializes all calls.
        let decoder = unsafe { &mut *(handle as *mut concat_media::decode::surface::SurfaceDecoder) };
        match decoder.next_frame() {
            Ok(None) => vec![0],
            Ok(Some(frame)) => {
                let Ok(generation) = i64::try_from(frame.generation) else {
                    return vec![-1];
                };
                let (editor_num, editor_den) = frame
                    .timestamp
                    .map(|time| (time.numerator(), time.denominator()))
                    .unwrap_or((0, 0));
                let (surface_num, surface_den) = frame
                    .surface_timestamp
                    .map(|time| (time.numerator(), time.denominator()))
                    .unwrap_or((0, 0));
                vec![1, generation, editor_num, editor_den, surface_num, surface_den]
            }
            Err(_) => {
                log::warn!("surface decoder: next frame failed");
                vec![-1]
            }
        }
    }))
    .unwrap_or_else(|_| vec![-1]);

    let new_array = unsafe { (**env).NewLongArray };
    let set_region = unsafe { (**env).SetLongArrayRegion };
    let (Some(new_array), Some(set_region)) = (new_array, set_region) else {
        return std::ptr::null_mut();
    };
    let Ok(length) = jni_sys::jsize::try_from(result.len()) else {
        return std::ptr::null_mut();
    };
    let array = unsafe { new_array(env, length) };
    if array.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { set_region(env, array, 0, length, result.as_ptr()) };
    array
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceSeek(
    _env: *mut JNIEnv,
    _class: jclass,
    handle: jni_sys::jlong,
    position_us: jni_sys::jlong,
) -> jni_sys::jboolean {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    if handle == 0 {
        return jni_sys::JNI_FALSE;
    }
    let sought = catch_unwind(AssertUnwindSafe(|| {
        let decoder = unsafe { &mut *(handle as *mut concat_media::decode::surface::SurfaceDecoder) };
        decoder
            .seek(concat_core::time::Rational::new(position_us, 1_000_000))
            .is_ok()
    }))
    .unwrap_or(false);
    if sought { jni_sys::JNI_TRUE } else { jni_sys::JNI_FALSE }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_artcraftandroid_capcraft_NativeContext_surfaceClose(
    _env: *mut JNIEnv,
    _class: jclass,
    handle: jni_sys::jlong,
) {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    if handle == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        drop(unsafe {
            Box::from_raw(handle as *mut concat_media::decode::surface::SurfaceDecoder)
        });
    }));
}
