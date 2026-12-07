// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Rec. 709 RGBA to NV12 on the GPU.
//!
//! The export path resolves its final SDR picture into an RGBA8 GPU texture.
//! This module converts that texture to NV12 in two compute passes, one for
//! luma and one for chroma, then reads back only the NV12 bytes: about 37.5%
//! of the RGBA readback size, with no CPU colour conversion. At 1080x1440,
//! that is about 2.33 MB instead of 6.22 MB per frame.
//!
//! The arithmetic is the one the encoder's own scaler is set up for: the
//! frame's gamma-encoded sRGB values go through the Rec. 709 coefficients
//! with no linearisation, into video range (16-235, 16-240) unless full
//! range is asked for. Chroma is the average of each 2x2 block, computed
//! before rounding. Output rows are padded to whole 32-bit words, as the
//! shader writes whole words; the padding is zero. The standalone RGBA-frame
//! adapter remains for parity tests; export passes the compositor texture
//! directly into the same kernel.

use std::sync::mpsc;

use concat_core::frame::Frame;

pub use concat_core::yuv::{Nv12, YuvRange};

/// Words per luma row, and per chroma row: both `ceil(width / 4)`.
fn words_per_row(width: u32) -> u32 {
    width.div_ceil(4)
}

/// The shader. Each invocation writes one whole 32-bit word, so no two
/// invocations touch the same word and no atomics are needed.
const SHADER: &str = r#"
struct Params {
    width: u32,
    height: u32,
    limited: u32,
    yw: u32,
    uvw: u32,
    uv_base: u32,
    _a: u32,
    _b: u32,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<u32>;

fn rgb_at(x: u32, y: u32) -> vec3<f32> {
    return textureLoad(src, vec2<i32>(i32(x), i32(y)), 0).rgb;
}

fn luma_of(rgb: vec3<f32>) -> f32 {
    return 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
}

fn code_y(y: f32) -> f32 {
    if (p.limited == 1u) {
        return clamp(16.0 + 219.0 * y, 16.0, 235.0);
    }
    return clamp(255.0 * y, 0.0, 255.0);
}

fn code_c(c: f32) -> f32 {
    if (p.limited == 1u) {
        return clamp(128.0 + 224.0 * c, 16.0, 240.0);
    }
    return clamp(128.0 + 255.0 * c, 0.0, 255.0);
}

// Unrounded U and V of one pixel: kept as floats so the 2x2 average is
// taken before rounding, as the reference does.
fn uv_of(x: u32, y: u32) -> vec2<f32> {
    let rgb = rgb_at(x, y);
    let yp = luma_of(rgb);
    let cb = (rgb.b - yp) / 1.8556;
    let cr = (rgb.r - yp) / 1.5748;
    return vec2<f32>(code_c(cb), code_c(cr));
}

@compute @workgroup_size(8, 8, 1)
fn luma(@builtin(global_invocation_id) id: vec3<u32>) {
    let wx = id.x;
    let y = id.y;
    if (wx >= p.yw || y >= p.height) {
        return;
    }
    var word: u32 = 0u;
    for (var k: u32 = 0u; k < 4u; k = k + 1u) {
        let x = wx * 4u + k;
        if (x < p.width) {
            let v = u32(round(code_y(luma_of(rgb_at(x, y)))));
            word = word | (v << (8u * k));
        }
    }
    dst[y * p.yw + wx] = word;
}

@compute @workgroup_size(8, 8, 1)
fn chroma(@builtin(global_invocation_id) id: vec3<u32>) {
    let wx = id.x;
    let cy = id.y;
    let ch = p.height / 2u;
    let cw = p.width / 2u;
    if (wx >= p.uvw || cy >= ch) {
        return;
    }
    var word: u32 = 0u;
    for (var k: u32 = 0u; k < 2u; k = k + 1u) {
        let cx = wx * 2u + k;
        if (cx < cw) {
            let x = cx * 2u;
            let y = cy * 2u;
            let uv = (uv_of(x, y) + uv_of(x + 1u, y)
                    + uv_of(x, y + 1u) + uv_of(x + 1u, y + 1u)) * 0.25;
            let u = u32(round(uv.x));
            let v = u32(round(uv.y));
            word = word | (u << (16u * k)) | (v << (16u * k + 8u));
        }
    }
    dst[p.uv_base + cy * p.uvw + wx] = word;
}
"#;

/// Converts finished RGBA frames to NV12 on a device it owns.
pub struct Nv12Converter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    luma: wgpu::ComputePipeline,
    chroma: wgpu::ComputePipeline,
    /// One updated-in-place parameter block; queue ordering keeps each submitted dispatch's values ordered.
    params_buffer: wgpu::Buffer,
    software: bool,
}

impl Nv12Converter {
    /// A converter on the default high-performance adapter, or `None` when
    /// the machine has no usable GPU or the adapter lacks compute support.
    pub fn new() -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()?;
        let software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("concat nv12"),
                required_limits: wgpu::Limits::default()
                    .or_worse_values_from(&adapter.limits())
                    .using_resolution(adapter.limits()),
                ..Default::default()
            }),
        )
        .ok()?;
        let mut converter = Self::try_on(device, queue)?;
        converter.software = software;
        Some(converter)
    }

    /// Makes a converter only where compute and storage buffers are supported.
    /// OpenGL ES implementations without compute fall back to the RGBA path.
    pub(crate) fn try_on(device: wgpu::Device, queue: wgpu::Queue) -> Option<Self> {
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < 1
            || limits.max_compute_workgroups_per_dimension == 0
            || limits.max_compute_workgroup_size_x < 8
            || limits.max_compute_workgroup_size_y < 8
            || limits.max_compute_invocations_per_workgroup < 64
        {
            return None;
        }
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let converter = Self::on(device.clone(), queue);
        let invalid = pollster::block_on(validation.pop());
        let exhausted = pollster::block_on(memory.pop());
        if let Some(error) = invalid.or(exhausted) {
            log::warn!("NV12 compute pipeline is unavailable on this adapter: {error}");
            return None;
        }
        Some(converter)
    }

    /// Whether the adapter is a software renderer. The export path should
    /// keep to the CPU conversion on those, which is faster there; the
    /// shader is still exact on them, which is what the tests use.
    pub fn is_software(&self) -> bool {
        self.software
    }

    /// A converter on a device the caller already has.
    pub fn on(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nv12"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nv12"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Uniform),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                entry(2, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nv12"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let luma = pipeline("luma");
        let chroma = pipeline("chroma");
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12 reusable params"),
            size: 8 * std::mem::size_of::<u32>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            device,
            queue,
            layout,
            luma,
            chroma,
            params_buffer,
            software: false,
        }
    }

    /// Returns the packed NV12 stride and storage-buffer size accepted by
    /// this device for the requested dimensions.
    pub(crate) fn output_layout(
        &self,
        width: u32,
        height: u32,
    ) -> Result<(usize, u64), String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!("NV12 needs non-zero even dimensions, not {width}x{height}"));
        }
        let yw = words_per_row(width);
        let uvw = words_per_row(width);
        let luma_words = u64::from(yw)
            .checked_mul(u64::from(height))
            .ok_or_else(|| "NV12 luma size overflow".to_owned())?;
        let chroma_words = u64::from(uvw)
            .checked_mul(u64::from(height / 2))
            .ok_or_else(|| "NV12 chroma size overflow".to_owned())?;
        let out_bytes = luma_words
            .checked_add(chroma_words)
            .and_then(|words| words.checked_mul(4))
            .ok_or_else(|| "NV12 output buffer size overflow".to_owned())?;
        let limits = self.device.limits();
        let luma_workgroups = yw.div_ceil(8);
        let chroma_workgroups = uvw.div_ceil(8);
        if out_bytes > limits.max_buffer_size
            || out_bytes > u64::from(limits.max_storage_buffer_binding_size)
            || luma_workgroups > limits.max_compute_workgroups_per_dimension
            || height.div_ceil(8) > limits.max_compute_workgroups_per_dimension
            || chroma_workgroups > limits.max_compute_workgroups_per_dimension
            || (height / 2).div_ceil(8) > limits.max_compute_workgroups_per_dimension
        {
            return Err("NV12 output or dispatch exceeds this device's compute/storage limits".into());
        }
        Ok((yw as usize * 4, out_bytes))
    }

    /// Records conversion of an already-resolved RGBA8 texture into a caller-
    /// owned NV12 storage buffer. The caller can recycle that buffer after
    /// its readback completes, avoiding per-frame GPU allocation churn.
    pub(crate) fn encode_texture_into(
        &self,
        source: &wgpu::TextureView,
        width: u32,
        height: u32,
        range: YuvRange,
        output: &wgpu::Buffer,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(usize, u64), String> {
        let (stride, out_bytes) = self.output_layout(width, height)?;
        if output.size() != out_bytes {
            return Err(format!(
                "NV12 output buffer has the wrong size: {} bytes, expected {out_bytes}",
                output.size()
            ));
        }
        let yw = words_per_row(width);
        let uvw = yw;
        let uv_base = yw
            .checked_mul(height)
            .ok_or_else(|| "NV12 plane offset overflow".to_owned())?;
        let params: [u32; 8] = [
            width,
            height,
            u32::from(range == YuvRange::Limited),
            yw,
            uvw,
            uv_base,
            0,
            0,
        ];
        // Reuse the converter-owned uniform buffer instead of allocating a
        // new GPU buffer and temporary Vec for every exported frame.
        let mut params_bytes = [0u8; 8 * std::mem::size_of::<u32>()];
        for (index, word) in params.iter().enumerate() {
            let offset = index * std::mem::size_of::<u32>();
            params_bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
        self.queue.write_buffer(&self.params_buffer, 0, &params_bytes);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nv12"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nv12"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &group, &[]);
            pass.set_pipeline(&self.luma);
            pass.dispatch_workgroups(yw.div_ceil(8), height.div_ceil(8), 1);
            pass.set_pipeline(&self.chroma);
            pass.dispatch_workgroups(uvw.div_ceil(8), (height / 2).div_ceil(8), 1);
        }
        Ok((stride, out_bytes))
    }

    /// Allocating adapter used by standalone callers and the CPU-frame parity
    /// tests. The export path uses encode_texture_into with its reusable pool.
    pub(crate) fn encode_texture(
        &self,
        source: &wgpu::TextureView,
        width: u32,
        height: u32,
        range: YuvRange,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(wgpu::Buffer, usize, u64), String> {
        let (stride, out_bytes) = self.output_layout(width, height)?;
        let output = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12 output"),
            size: out_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.encode_texture_into(source, width, height, range, &output, encoder)?;
        Ok((output, stride, out_bytes))
    }

    /// Converts an RGBA frame to NV12. Export uses the texture method directly
    /// on the compositor's resolved texture; this method remains the CPU-frame
    /// adapter used by parity tests and standalone callers.
    pub fn convert(&self, frame: &Frame, range: YuvRange) -> Result<Nv12, String> {
        let (width, height) = (frame.width(), frame.height());
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!("NV12 needs even dimensions, not {width}x{height}"));
        }
        let bytes_per_row = width
            .checked_mul(4)
            .ok_or_else(|| "RGBA source row size overflow".to_owned())?;
        let source = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nv12 source"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            frame.pixels(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = source.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nv12"),
            });
        let (output, stride, out_bytes) =
            self.encode_texture(&view, width, height, range, &mut encoder)?;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12 staging"),
            size: out_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, out_bytes);
        self.queue.submit([encoder.finish()]);

        let slice = staging.slice(..);
        let (sent, mapped) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sent.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("NV12: the device did not finish: {error}"))?;
        mapped
            .recv()
            .map_err(|_| "NV12: the device never answered".to_owned())?
            .map_err(|error| format!("NV12: the answer would not map: {error}"))?;
        let data = {
            let bytes = slice
                .get_mapped_range()
                .map_err(|error| format!("NV12: {error}"))?;
            bytes.to_vec()
        };
        staging.unmap();

        Ok(Nv12 {
            width,
            height,
            range,
            y_stride: stride,
            uv_stride: stride,
            data,
        })
    }
}

/// The CPU version of the same arithmetic. The shader is checked against
/// this, byte for byte within rounding, so the GPU path is not trusted on
/// faith.
pub fn reference(frame: &Frame, range: YuvRange) -> Result<Nv12, String> {
    let (width, height) = (frame.width(), frame.height());
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(format!("NV12 needs even dimensions, not {width}x{height}"));
    }
    let limited = range == YuvRange::Limited;
    let code_y = |y: f32| {
        if limited {
            (16.0 + 219.0 * y).clamp(16.0, 235.0)
        } else {
            (255.0 * y).clamp(0.0, 255.0)
        }
    };
    let code_c = |c: f32| {
        if limited {
            (128.0 + 224.0 * c).clamp(16.0, 240.0)
        } else {
            (128.0 + 255.0 * c).clamp(0.0, 255.0)
        }
    };
    let rgb = |x: u32, y: u32| {
        let at = ((y * width + x) * 4) as usize;
        let p = &frame.pixels()[at..at + 4];
        [
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        ]
    };
    let luma_of = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let uv_of = |x: u32, y: u32| {
        let c = rgb(x, y);
        let yp = luma_of(c);
        [code_c((c[2] - yp) / 1.8556), code_c((c[0] - yp) / 1.5748)]
    };

    let stride_words = words_per_row(width) as usize;
    let y_stride = stride_words * 4;
    let uv_stride = stride_words * 4;
    let ch = (height / 2) as usize;
    let mut data = vec![0u8; y_stride * height as usize + uv_stride * ch];
    for y in 0..height {
        for x in 0..width {
            let v = code_y(luma_of(rgb(x, y))).round() as u8;
            data[y as usize * y_stride + x as usize] = v;
        }
    }
    let base = y_stride * height as usize;
    for cy in 0..height / 2 {
        for cx in 0..width / 2 {
            let (x, y) = (cx * 2, cy * 2);
            let samples = [
                uv_of(x, y),
                uv_of(x + 1, y),
                uv_of(x, y + 1),
                uv_of(x + 1, y + 1),
            ];
            let u = samples.iter().map(|s| s[0]).sum::<f32>() * 0.25;
            let v = samples.iter().map(|s| s[1]).sum::<f32>() * 0.25;
            let at = base + cy as usize * uv_stride + cx as usize * 2;
            data[at] = u.round() as u8;
            data[at + 1] = v.round() as u8;
        }
    }
    Ok(Nv12 {
        width,
        height,
        range,
        y_stride,
        uv_stride,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame with every channel moving at its own rate, so a wrong channel,
    /// a wrong weight or a wrong pixel index shows up.
    fn pattern(width: u32, height: u32, seed: u32) -> Frame {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let noise = (state >> 16) as u8;
                pixels.push(((x * 255) / width.max(1)) as u8);
                pixels.push(((y * 255) / height.max(1)) as u8);
                pixels.push(noise);
                pixels.push(255);
            }
        }
        Frame::from_rgba(width, height, pixels).expect("a frame of the right size")
    }

    fn converter_or_skip() -> Option<Nv12Converter> {
        match Nv12Converter::new() {
            Some(converter) => Some(converter),
            None => {
                assert!(
                    std::env::var_os("CONCAT_REQUIRE_NV12").is_none(),
                    "CONCAT_REQUIRE_NV12 is set but no compatible NV12 compute adapter is usable"
                );
                None
            }
        }
    }

    /// Every byte, padding included, agrees with the CPU reference within
    /// rounding: the shader and the reference run the same formula.
    fn assert_matches(gpu: &Nv12, cpu: &Nv12) {
        assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height));
        assert_eq!((gpu.y_stride, gpu.uv_stride), (cpu.y_stride, cpu.uv_stride));
        assert_eq!(gpu.data.len(), cpu.data.len());
        let worst = gpu
            .data
            .iter()
            .zip(&cpu.data)
            .enumerate()
            .map(|(at, (g, c))| (at, (i32::from(*g) - i32::from(*c)).abs()))
            .max_by_key(|(_, d)| *d)
            .unwrap_or((0, 0));
        assert!(
            worst.1 <= 1,
            "{}x{}: byte {} differs by {} (gpu {}, cpu {})",
            gpu.width,
            gpu.height,
            worst.0,
            worst.1,
            gpu.data[worst.0],
            cpu.data[worst.0]
        );
    }

    #[test]
    fn the_gpu_matches_the_reference_in_both_ranges() {
        let Some(converter) = converter_or_skip() else {
            return;
        };
        for (width, height) in [(2, 2), (6, 4), (8, 8), (16, 10), (64, 48), (122, 66)] {
            let frame = pattern(width, height, width * 31 + height);
            for range in [YuvRange::Limited, YuvRange::Full] {
                let gpu = converter.convert(&frame, range).expect("the GPU converts");
                let cpu = reference(&frame, range).expect("the reference converts");
                assert_matches(&gpu, &cpu);
            }
        }
    }

    #[test]
    fn primaries_and_grey_land_on_their_known_codes() {
        let Some(converter) = converter_or_skip() else {
            return;
        };
        // A 4x4 frame of four 2x2 blocks: white, black, red, green.
        let blocks = [
            [255u8, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 255],
        ];
        let mut pixels = Vec::new();
        for y in 0..4u32 {
            for x in 0..4u32 {
                let block = (x / 2 + 2 * (y / 2)) as usize;
                pixels.extend_from_slice(&blocks[block]);
            }
        }
        let frame = Frame::from_rgba(4, 4, pixels).expect("a frame");
        let gpu = converter
            .convert(&frame, YuvRange::Limited)
            .expect("converts");
        // Limited-range white is luma 235, black 16, and grey chroma sits at 128.
        assert_eq!(gpu.y_plane()[0], 235, "white luma");
        assert_eq!(gpu.y_plane()[2], 16, "black luma");
        let uv = gpu.uv_plane();
        assert_eq!((uv[0], uv[1]), (128, 128), "white chroma is neutral");
        assert_eq!((uv[2], uv[3]), (128, 128), "black chroma is neutral");
        // Red has high V (Cr), green has low U and V.
        assert!(uv[4 + 1] > 150, "red pushes V up: {}", uv[4 + 1]);
        assert!(uv[6] < 110 && uv[7] < 110, "green pulls U and V down");
    }

    #[test]
    fn odd_dimensions_are_refused_before_any_work() {
        let frame = Frame::from_rgba(3, 2, vec![0; 3 * 2 * 4]).expect("a frame");
        assert!(reference(&frame, YuvRange::Limited).is_err());
        if let Some(converter) = converter_or_skip() {
            assert!(converter.convert(&frame, YuvRange::Full).is_err());
        }
    }

    #[test]
    fn padding_past_the_visible_width_is_zero() {
        let Some(converter) = converter_or_skip() else {
            return;
        };
        // Width 6 is not a whole number of words: the last word of each row
        // has two bytes past the picture, and those must come back zero.
        let frame = pattern(6, 4, 7);
        let gpu = converter
            .convert(&frame, YuvRange::Limited)
            .expect("converts");
        assert_eq!(gpu.y_stride, 8);
        for row in 0..4 {
            assert_eq!(
                &gpu.y_plane()[row * 8 + 6..row * 8 + 8],
                &[0, 0],
                "luma row {row}"
            );
        }
        for row in 0..2 {
            assert_eq!(
                &gpu.uv_plane()[row * 8 + 6..row * 8 + 8],
                &[0, 0],
                "chroma row {row}"
            );
        }
    }
}
