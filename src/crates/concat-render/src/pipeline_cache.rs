// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A persistent cache of the GPU pipelines a device has already compiled.
//!
//! Most phone GPU drivers leave pipeline caching to the application, and a
//! launch otherwise pays for compiling every shader again - seen as
//! queue-wait spikes of tens of milliseconds on the first frames. wgpu's
//! pipeline cache holds what a device compiled; this module keeps one file
//! per compositor under a folder the application names, and the next
//! launch's pipelines are created from it. The bytes only ever go back to
//! the call they came from, and wgpu validates them against the device and
//! its own version, so a stale or foreign file costs a compile, not a
//! crash: with `fallback` set, data it cannot use is dropped and default
//! caching takes over.

use std::path::PathBuf;

/// The folder the application names for pipeline caches, when it does.
fn dir() -> Option<PathBuf> {
    std::env::var_os("AURORA_PIPELINE_CACHE_DIR")
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty())
}

/// A cache seeded with what earlier runs of this build compiled, or `None`
/// where the application names no folder or the device has no pipeline-cache
/// support. A first launch has no file yet, and is still handed an empty
/// cache: the pipelines it creates are recorded into it, [`store`] writes
/// them out, and the next launch starts warm.
///
/// # Safety
///
/// `create_pipeline_cache` is unsafe because its data must have come from
/// `PipelineCache::get_data`. These bytes were written by [`store`] from
/// exactly that call, into the application's own cache folder; wgpu
/// re-validates them against the adapter and its own format, and
/// `fallback: true` turns data it cannot use into an empty cache.
pub fn load(device: &wgpu::Device, name: &str) -> Option<wgpu::PipelineCache> {
    if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
        return None;
    }
    let dir = dir()?;
    let data = std::fs::read(dir.join(format!("{name}.bin")))
        .ok()
        .filter(|data| !data.is_empty());
    match &data {
        Some(data) => log::info!("pipeline cache {name}: {} bytes read", data.len()),
        None => log::info!("pipeline cache {name}: nothing written yet"),
    }
    Some(unsafe {
        device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
            label: Some(&format!("concat {name} pipeline cache")),
            data: data.as_deref(),
            fallback: true,
        })
    })
}

/// Writes the cache's bytes, when it holds any, under a temporary name
/// moved into place only when whole, so a crash mid-write leaves the last
/// good file. Logs how many bytes went.
pub fn store(cache: &wgpu::PipelineCache, name: &str) {
    let Some(dir) = dir() else {
        return;
    };
    let Some(data) = cache.get_data() else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // A temporary name unique to this process and call: two writers that
    // race on one name would otherwise interleave their bytes.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = dir.join(format!("{name}.{}.{unique}.tmp", std::process::id()));
    let file = dir.join(format!("{name}.bin"));
    let written = std::fs::write(&temporary, &data).is_ok();
    if written && std::fs::rename(&temporary, &file).is_ok() {
        log::info!("pipeline cache {name}: {} bytes written", data.len());
    } else {
        let _ = std::fs::remove_file(&temporary);
    }
}
