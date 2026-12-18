// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Android Vulkan device bootstrap for the future AHardwareBuffer import path.
//!
//! This only opens a WGPU device with the Android external-memory extensions
//! enabled. It does not create decoder surfaces or import AHardwareBuffers.

use std::ffi::CStr;

use wgpu::{Adapter, Device, DeviceDescriptor, Queue};

/// Opens the selected Vulkan adapter through HAL with the AHB extensions.
///
/// Returns None when the device is not eligible or HAL opening/adoption
/// fails. The caller must retain the ordinary request_device fallback.
pub(super) fn try_open_ahb_device(
    adapter: &Adapter,
    descriptor: &DeviceDescriptor<'_>,
) -> Option<(Device, Queue)> {
    let info = adapter.get_info();
    // SAFETY: We only inspect the HAL adapter and open a device on the exact
    // WGPU adapter passed by the caller. The resulting device is immediately
    // adopted back into that same adapter below.
    let Some(hal_adapter) = (unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }) else {
        log::info!(
            "compositor: {} did not expose a Vulkan HAL adapter; using standard wgpu device",
            info.name
        );
        return None;
    };

    let physical_device = hal_adapter.raw_physical_device();
    let raw_instance = hal_adapter.shared_instance().raw_instance();
    let api_version = hal_adapter
        .physical_device_capabilities()
        .properties()
        .api_version;
    if api_version < ash::vk::API_VERSION_1_1 {
        log::info!(
            "compositor: {} Vulkan API is below the AHB bootstrap minimum 1.1; using standard wgpu device",
            info.name
        );
        return None;
    }

    // SAFETY: Both handles come from the live HAL adapter guard above.
    let advertised = match unsafe {
        raw_instance.enumerate_device_extension_properties(physical_device)
    } {
        Ok(extensions) => extensions,
        Err(error) => {
            log::warn!(
                "compositor: {} could not enumerate Vulkan device extensions: {error:?}; using standard wgpu device",
                info.name
            );
            return None;
        }
    };
    let supports = |wanted: &CStr| {
        advertised.iter().any(|property| {
            // Vulkan guarantees NUL-terminated extension_name.
            let name = unsafe { CStr::from_ptr(property.extension_name.as_ptr()) };
            name == wanted
        })
    };
    let ahb = ash::android::external_memory_android_hardware_buffer::NAME;
    let foreign = ash::ext::queue_family_foreign::NAME;
    if !supports(ahb) || !supports(foreign) {
        log::info!(
            "compositor: {} does not advertise both Android AHB and foreign queue-family extensions; using standard wgpu device",
            info.name
        );
        return None;
    }

    // SAFETY: The physical device advertises both extensions. We preserve
    // all wgpu-selected features, limits, and device extensions, adding only
    // these two supported extensions.
    let hal_device = match unsafe {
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
    } {
        Ok(device) => device,
        Err(error) => {
            log::warn!(
                "compositor: {} could not open AHB-capable Vulkan HAL device: {error:?}; using standard wgpu device",
                info.name
            );
            return None;
        }
    };

    let enabled = hal_device.device.enabled_device_extensions();
    if !enabled.contains(&ahb) || !enabled.contains(&foreign) {
        log::warn!(
            "compositor: {} Vulkan HAL device did not retain the requested Android external-memory extensions; using standard wgpu device",
            info.name
        );
        return None;
    }

    // SAFETY: hal_device was opened from this exact adapter and the descriptor
    // requests the same feature set passed to open_with_callback above.
    match unsafe { adapter.create_device_from_hal(hal_device, descriptor) } {
        Ok(opened) => {
            log::info!(
                "compositor: {} opened Vulkan HAL device with Android AHB external-memory support",
                info.name
            );
            Some(opened)
        }
        Err(error) => {
            log::warn!(
                "compositor: {} could not adopt AHB-capable HAL device into wgpu: {error:?}; using standard wgpu device",
                info.name
            );
            None
        }
    }
}
