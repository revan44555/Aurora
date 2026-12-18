// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Android Vulkan device bootstrap for the future AHardwareBuffer import path.
//!
//! This only opens a WGPU device with the Android external-memory extensions
//! enabled. It does not create decoder surfaces or import AHardwareBuffers.

use std::ffi::CStr;

use wgpu::{Adapter, Device, DeviceDescriptor, Queue};

/// Android NDK descriptor copied from a live AHardwareBuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AhbBufferDescriptor {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub format: u32,
    pub usage: u64,
    pub stride: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AhbDescriptorError {
    NullBuffer,
    EmptyDimensions,
    NotSingleLayer,
    MissingGpuSampledImageUsage,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NativeAhbDescriptor {
    width: u32,
    height: u32,
    layers: u32,
    format: u32,
    usage: u64,
    stride: u32,
    reserved0: u32,
    reserved1: u64,
}

// Keep the FFI layout pinned to the 40-byte NDK AHardwareBuffer_Desc ABI.
const _: () = assert!(std::mem::size_of::<NativeAhbDescriptor>() == 40);
const _: () = assert!(std::mem::align_of::<NativeAhbDescriptor>() == 8);

#[link(name = "android")]
unsafe extern "C" {
    fn AHardwareBuffer_describe(
        buffer: *const ash::vk::AHardwareBuffer,
        out_description: *mut NativeAhbDescriptor,
    );
}

const AHB_USAGE_GPU_SAMPLED_IMAGE: u64 = 1 << 8;

fn validate_ahb_descriptor(
    descriptor: AhbBufferDescriptor,
) -> Result<AhbBufferDescriptor, AhbDescriptorError> {
    if descriptor.width == 0 || descriptor.height == 0 {
        return Err(AhbDescriptorError::EmptyDimensions);
    }
    if descriptor.layers != 1 {
        return Err(AhbDescriptorError::NotSingleLayer);
    }
    if descriptor.usage & AHB_USAGE_GPU_SAMPLED_IMAGE == 0 {
        return Err(AhbDescriptorError::MissingGpuSampledImageUsage);
    }
    Ok(descriptor)
}

/// Reads dimensions, format, usage and pixel stride from the producer allocation.
///
/// # Safety
/// buffer must be a live AHardwareBuffer reference for the duration of the call.
/// This function borrows the buffer and does not acquire or release it.
pub(super) unsafe fn describe_ahb(
    buffer: *const ash::vk::AHardwareBuffer,
) -> Result<AhbBufferDescriptor, AhbDescriptorError> {
    if buffer.is_null() {
        return Err(AhbDescriptorError::NullBuffer);
    }
    let mut native = NativeAhbDescriptor::default();
    // SAFETY: The caller guarantees a live pointer and the output matches the
    // NDK AHardwareBuffer_Desc repr(C) layout.
    unsafe { AHardwareBuffer_describe(buffer, &mut native) };
    validate_ahb_descriptor(AhbBufferDescriptor {
        width: native.width,
        height: native.height,
        layers: native.layers,
        format: native.format,
        usage: native.usage,
        stride: native.stride,
    })
}

/// The Vulkan allocation and sampling metadata reported for one live AHardwareBuffer.
#[derive(Clone, Copy, Debug)]
pub(super) struct AhbProperties {
    pub allocation_size: ash::vk::DeviceSize,
    pub memory_type_bits: u32,
    pub format: ash::vk::Format,
    pub external_format: u64,
    pub format_features: ash::vk::FormatFeatureFlags,
    pub components: ash::vk::ComponentMapping,
    pub ycbcr_model: ash::vk::SamplerYcbcrModelConversion,
    pub ycbcr_range: ash::vk::SamplerYcbcrRange,
    pub x_chroma_offset: ash::vk::ChromaLocation,
    pub y_chroma_offset: ash::vk::ChromaLocation,
}

/// Allocation parameters validated against the importing physical device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AhbImportRequirements {
    pub allocation_size: ash::vk::DeviceSize,
    pub memory_type_index: u32,
}

/// Why Vulkan's queried allocation metadata cannot be used for an import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AhbImportRequirementsError {
    EmptyAllocation,
    NoCompatibleMemoryType,
    MemoryTypeIndexOutOfRange,
}

/// Selects one memory type permitted by the AHB query and physical device.
///
/// Vulkan's AHB query returns the authoritative memory type bitmask. No
/// additional memory property flags are required for an imported AHB.
fn prepare_ahb_import(
    properties: &AhbProperties,
    physical_device_memory_type_count: u32,
) -> Result<AhbImportRequirements, AhbImportRequirementsError> {
    if properties.allocation_size == 0 {
        return Err(AhbImportRequirementsError::EmptyAllocation);
    }
    if properties.memory_type_bits == 0 {
        return Err(AhbImportRequirementsError::NoCompatibleMemoryType);
    }
    let memory_type_index = properties.memory_type_bits.trailing_zeros();
    if memory_type_index >= physical_device_memory_type_count {
        return Err(AhbImportRequirementsError::MemoryTypeIndexOutOfRange);
    }
    Ok(AhbImportRequirements {
        allocation_size: properties.allocation_size,
        memory_type_index,
    })
}

/// Sampling route selected from the format metadata returned by Vulkan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AhbSamplingPath {
    /// The imported image has a concrete Vulkan format and can be sampled as-is.
    ConcreteFormat(ash::vk::Format),
    /// The image uses Android's external-format mechanism and needs YCbCr handling.
    ExternalYcbcr(u64),
}

/// Why the queried AHardwareBuffer cannot be sampled by the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AhbFormatError {
    ExternalFormatWithConcreteVkFormat,
    MissingSampledImageFeature,
    UndefinedConcreteFormat,
}

/// Classifies the only two supported sampling paths without guessing the format.
///
/// External-format buffers must be resolved with Vulkan YCbCr conversion into a
/// regular sampled image before entering the generic WGPU compositor. A concrete
/// format may be imported directly only after its usage and image-format
/// properties have also been validated.
pub(super) fn classify_ahb_sampling_path(
    properties: &AhbProperties,
) -> Result<AhbSamplingPath, AhbFormatError> {
    // Vulkan requires format == UNDEFINED whenever externalFormat is non-zero.
    // Reject inconsistent metadata rather than creating an image with an
    // ambiguous VkFormat / VkExternalFormatANDROID pair.
    if properties.external_format != 0 && properties.format != ash::vk::Format::UNDEFINED {
        return Err(AhbFormatError::ExternalFormatWithConcreteVkFormat);
    }
    if !properties
        .format_features
        .contains(ash::vk::FormatFeatureFlags::SAMPLED_IMAGE)
    {
        return Err(AhbFormatError::MissingSampledImageFeature);
    }
    if properties.external_format != 0 {
        return Ok(AhbSamplingPath::ExternalYcbcr(properties.external_format));
    }
    if properties.format == ash::vk::Format::UNDEFINED {
        return Err(AhbFormatError::UndefinedConcreteFormat);
    }
    Ok(AhbSamplingPath::ConcreteFormat(properties.format))
}

/// Failure to query AHardwareBuffer metadata on the compositor's Vulkan device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AhbQueryError {
    NotVulkan,
    ExtensionNotEnabled,
    ForeignQueueFamilyExtensionNotEnabled,
    Vulkan(ash::vk::Result),
}

/// Queries the allocation and format properties for an Android hardware buffer.
///
/// # Safety
///
/// `buffer` must point to a live AHardwareBuffer reference for the entire call.
/// The caller must keep the producer's AImage (or an independently acquired
/// AHardwareBuffer reference) alive while this function runs. This function
/// borrows the buffer only; it does not acquire or release an AHardwareBuffer
/// reference and does not transfer queue ownership or establish GPU
/// synchronization.
pub(super) unsafe fn query_ahb_properties(
    device: &Device,
    buffer: *const ash::vk::AHardwareBuffer,
) -> Result<AhbProperties, AhbQueryError> {
    // SAFETY: The caller provides a live WGPU device. The HAL guard keeps the
    // exact Vulkan device alive for the duration of the query.
    let Some(hal_device) = (unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }) else {
        return Err(AhbQueryError::NotVulkan);
    };
    let ahb_extension = ash::android::external_memory_android_hardware_buffer::NAME;
    let enabled_extensions = hal_device.enabled_device_extensions();
    if !enabled_extensions.contains(&ahb_extension) {
        return Err(AhbQueryError::ExtensionNotEnabled);
    }
    // Imported decoder images must be transitioned between the producer's
    // external queue ownership and the compositor queue. Do not report the
    // device as AHB-import capable if the foreign queue-family extension was
    // not enabled, even though the metadata query itself would still work.
    if !enabled_extensions.contains(&ash::ext::queue_family_foreign::NAME) {
        return Err(AhbQueryError::ForeignQueueFamilyExtensionNotEnabled);
    }

    let extension = ash::android::external_memory_android_hardware_buffer::Device::new(
        hal_device.shared_instance().raw_instance(),
        hal_device.raw_device(),
    );
    let mut format_properties = ash::vk::AndroidHardwareBufferFormatPropertiesANDROID::default();
    let mut properties = ash::vk::AndroidHardwareBufferPropertiesANDROID::default()
        .push_next(&mut format_properties);

    // SAFETY: The caller guarantees the AHardwareBuffer pointer remains valid;
    // the extension is enabled on this exact Vulkan device and the output
    // structures are initialized with their Vulkan structure type tags.
    unsafe { extension.get_android_hardware_buffer_properties(buffer, &mut properties) }
        .map_err(AhbQueryError::Vulkan)?;

    Ok(AhbProperties {
        allocation_size: properties.allocation_size,
        memory_type_bits: properties.memory_type_bits,
        format: format_properties.format,
        external_format: format_properties.external_format,
        format_features: format_properties.format_features,
        components: format_properties.sampler_ycbcr_conversion_components,
        ycbcr_model: format_properties.suggested_ycbcr_model,
        ycbcr_range: format_properties.suggested_ycbcr_range,
        x_chroma_offset: format_properties.suggested_x_chroma_offset,
        y_chroma_offset: format_properties.suggested_y_chroma_offset,
    })
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(format: ash::vk::Format, external_format: u64) -> AhbProperties {
        AhbProperties {
            allocation_size: 4096,
            memory_type_bits: 1,
            format,
            external_format,
            format_features: ash::vk::FormatFeatureFlags::SAMPLED_IMAGE,
            components: ash::vk::ComponentMapping {
                r: ash::vk::ComponentSwizzle::IDENTITY,
                g: ash::vk::ComponentSwizzle::IDENTITY,
                b: ash::vk::ComponentSwizzle::IDENTITY,
                a: ash::vk::ComponentSwizzle::IDENTITY,
            },
            ycbcr_model: ash::vk::SamplerYcbcrModelConversion::RGB_IDENTITY,
            ycbcr_range: ash::vk::SamplerYcbcrRange::ITU_FULL,
            x_chroma_offset: ash::vk::ChromaLocation::COSITED_EVEN,
            y_chroma_offset: ash::vk::ChromaLocation::COSITED_EVEN,
        }
    }


    #[test]
    fn ahb_descriptor_requires_nonzero_dimensions() {
        let mut value = AhbBufferDescriptor {
            width: 0,
            height: 1080,
            layers: 1,
            format: 0x22,
            usage: AHB_USAGE_GPU_SAMPLED_IMAGE,
            stride: 1920,
        };
        assert_eq!(
            validate_ahb_descriptor(value),
            Err(AhbDescriptorError::EmptyDimensions)
        );
        value.width = 1920;
        value.height = 0;
        assert_eq!(
            validate_ahb_descriptor(value),
            Err(AhbDescriptorError::EmptyDimensions)
        );
    }

    #[test]
    fn ahb_descriptor_requires_one_layer_and_sampled_usage() {
        let base = AhbBufferDescriptor {
            width: 1920,
            height: 1080,
            layers: 2,
            format: 0x22,
            usage: AHB_USAGE_GPU_SAMPLED_IMAGE,
            stride: 1920,
        };
        assert_eq!(
            validate_ahb_descriptor(base),
            Err(AhbDescriptorError::NotSingleLayer)
        );
        let no_sampled_usage = AhbBufferDescriptor {
            layers: 1,
            usage: 0,
            ..base
        };
        assert_eq!(
            validate_ahb_descriptor(no_sampled_usage),
            Err(AhbDescriptorError::MissingGpuSampledImageUsage)
        );
    }

    #[test]
    fn valid_ahb_descriptor_preserves_pixel_stride_and_format() {
        let descriptor = AhbBufferDescriptor {
            width: 1920,
            height: 1080,
            layers: 1,
            format: 0x22,
            usage: AHB_USAGE_GPU_SAMPLED_IMAGE,
            stride: 2048,
        };
        assert_eq!(validate_ahb_descriptor(descriptor), Ok(descriptor));
        assert_eq!(descriptor.stride, 2048);
    }


    #[test]
    fn ahb_import_uses_first_compatible_memory_type() {
        let properties = properties(ash::vk::Format::R8G8B8A8_UNORM, 0);
        let requirements = prepare_ahb_import(&properties, 8).expect("compatible memory type");
        assert_eq!(
            requirements,
            AhbImportRequirements {
                allocation_size: 4096,
                memory_type_index: 0,
            }
        );
    }

    #[test]
    fn ahb_import_rejects_zero_allocation_size() {
        let mut properties = properties(ash::vk::Format::R8G8B8A8_UNORM, 0);
        properties.allocation_size = 0;
        assert_eq!(
            prepare_ahb_import(&properties, 8),
            Err(AhbImportRequirementsError::EmptyAllocation)
        );
    }

    #[test]
    fn ahb_import_rejects_empty_memory_type_mask() {
        let mut properties = properties(ash::vk::Format::R8G8B8A8_UNORM, 0);
        properties.memory_type_bits = 0;
        assert_eq!(
            prepare_ahb_import(&properties, 8),
            Err(AhbImportRequirementsError::NoCompatibleMemoryType)
        );
    }

    #[test]
    fn ahb_import_rejects_memory_type_outside_device_limit() {
        let mut properties = properties(ash::vk::Format::R8G8B8A8_UNORM, 0);
        properties.memory_type_bits = 1 << 7;
        assert_eq!(
            prepare_ahb_import(&properties, 7),
            Err(AhbImportRequirementsError::MemoryTypeIndexOutOfRange)
        );
    }

    #[test]
    fn concrete_format_is_selected_without_external_format() {
        let result = classify_ahb_sampling_path(&properties(ash::vk::Format::R8G8B8A8_UNORM, 0));
        assert_eq!(
            result,
            Ok(AhbSamplingPath::ConcreteFormat(
                ash::vk::Format::R8G8B8A8_UNORM
            ))
        );
    }

    #[test]
    fn external_format_requires_ycbcr_path() {
        let result = classify_ahb_sampling_path(&properties(ash::vk::Format::UNDEFINED, 42));
        assert_eq!(result, Ok(AhbSamplingPath::ExternalYcbcr(42)));
    }

    #[test]
    fn external_format_with_concrete_vk_format_is_rejected() {
        assert_eq!(
            classify_ahb_sampling_path(&properties(ash::vk::Format::R8G8B8A8_UNORM, 42)),
            Err(AhbFormatError::ExternalFormatWithConcreteVkFormat)
        );
    }

    #[test]
    fn non_sampled_ahb_is_rejected() {
        let mut properties = properties(ash::vk::Format::R8G8B8A8_UNORM, 0);
        properties.format_features = ash::vk::FormatFeatureFlags::empty();
        assert_eq!(
            classify_ahb_sampling_path(&properties),
            Err(AhbFormatError::MissingSampledImageFeature)
        );
    }

    #[test]
    fn undefined_format_without_external_format_is_rejected() {
        assert_eq!(
            classify_ahb_sampling_path(&properties(ash::vk::Format::UNDEFINED, 0)),
            Err(AhbFormatError::UndefinedConcreteFormat)
        );
    }
}
