//! Optional GPU-accelerated sub-pixel image blitter powered by `wgpu`
//! (Metal on macOS, Vulkan on Linux, DirectX 12 on Windows).
//!
//! Enable with `--features gpu`. Uploads source `Pixmap` images to GPU textures
//! once (keyed by `Arc::as_ptr`) and samples them with hardware bilinear filtering
//! (`FilterMode::Linear`), eliminating sub-pixel integer-snapping jitter during slow
//! Ken Burns zooms and pans.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use bytemuck::{Pod, Zeroable};
use tiny_skia::{Pixmap, Transform};

const SHADER_WGSL: &str = r#"
struct Uniforms {
    // Source-to-dest affine inverse or direct quad NDC bounds + opacity
    rect: vec4<f32>,    // (x0_ndc, y0_ndc, x1_ndc, y1_ndc)
    params: vec4<f32>,  // (opacity, 0, 0, 0)
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var t_src: texture_2d<f32>;
@group(0) @binding(2) var s_src: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let x = mix(u.rect.x, u.rect.z, c.x);
    let y = mix(u.rect.y, u.rect.w, c.y);
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = c;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let col = textureSample(t_src, s_src, in.uv);
    return col * u.params.x;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    rect: [f32; 4],
    params: [f32; 4],
}

struct CachedTex {
    width: u32,
    height: u32,
    view: wgpu::TextureView,
}

struct GpuState {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    textures: HashMap<usize, CachedTex>,
    target_w: u32,
    target_h: u32,
    target_tex: Option<wgpu::Texture>,
    readback_buf: Option<wgpu::Buffer>,
}

static GPU_CTX: OnceLock<Option<Mutex<GpuState>>> = OnceLock::new();

fn init_gpu() -> Option<Mutex<GpuState>> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("rustmotion-gpu"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .ok()?;

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rustmotion-blit-shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rustmotion-blit-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rustmotion-blit-layout"),
        bind_group_layouts: &[&bind_group_layout],
        push_constant_ranges: &[],
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("rustmotion-blit-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: "vs_main",
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: "fs_main",
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("rustmotion-linear-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rustmotion-blit-uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    Some(Mutex::new(GpuState {
        device,
        queue,
        pipeline,
        bind_group_layout,
        sampler,
        uniform_buf,
        textures: HashMap::new(),
        target_w: 0,
        target_h: 0,
        target_tex: None,
        readback_buf: None,
    }))
}

/// Returns `true` if a hardware GPU adapter (Metal / Vulkan / DX12) initialized successfully.
pub fn is_available() -> bool {
    GPU_CTX.get_or_init(init_gpu).is_some()
}

fn aligned_bytes_per_row(width: u32) -> u32 {
    let unaligned = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    unaligned.div_ceil(align) * align
}

/// Hardware-accelerated sub-pixel bilinear image blit onto `dst` for axis-aligned
/// scale + translate transforms (such as Ken Burns zoom & pan).
/// Returns `false` if GPU is unavailable or `ts` contains rotation/skew (caller falls back to CPU).
pub fn blit_image_gpu(dst: &mut Pixmap, src: &Arc<Pixmap>, ts: Transform, opacity: f32) -> bool {
    if ts.kx != 0.0 || ts.ky != 0.0 || ts.sx <= 0.0 || ts.sy <= 0.0 || opacity <= 0.0 {
        return false;
    }
    let Some(lock) = GPU_CTX.get_or_init(init_gpu).as_ref() else {
        return false;
    };
    let Ok(mut st) = lock.lock() else {
        return false;
    };

    let dw = dst.width();
    let dh = dst.height();
    let sw = src.width();
    let sh = src.height();
    if dw == 0 || dh == 0 || sw == 0 || sh == 0 {
        return true;
    }

    // Ensure render target & readback buffer match destination dimensions
    let padded_row = aligned_bytes_per_row(dw);
    if st.target_w != dw || st.target_h != dh || st.target_tex.is_none() {
        let tex = st.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rustmotion-target"),
            size: wgpu::Extent3d { width: dw, height: dh, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let rbuf = st.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rustmotion-readback"),
            size: (padded_row * dh) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        st.target_w = dw;
        st.target_h = dh;
        st.target_tex = Some(tex);
        st.readback_buf = Some(rbuf);
    }

    // Upload source image to VRAM once per Arc<Pixmap> pointer
    let key = Arc::as_ptr(src) as usize;
    let needs_upload = st
        .textures
        .get(&key)
        .map_or(true, |c| c.width != sw || c.height != sh);
    if needs_upload {
        if st.textures.len() > 64 {
            st.textures.clear();
        }
        let tex = st.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rustmotion-src-tex"),
            size: wgpu::Extent3d { width: sw, height: sh, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        st.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            src.data(),
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(sw * 4),
                rows_per_image: Some(sh),
            },
            wgpu::Extent3d { width: sw, height: sh, depth_or_array_layers: 1 },
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        st.textures.insert(key, CachedTex { width: sw, height: sh, view });
    }

    // Upload current destination backdrop so alpha-blending preserves layers below
    let target_tex = st.target_tex.as_ref().unwrap();
    st.queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: target_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        dst.data(),
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(dw * 4),
            rows_per_image: Some(dh),
        },
        wgpu::Extent3d { width: dw, height: dh, depth_or_array_layers: 1 },
    );

    // Compute exact sub-pixel NDC quad bounds from `ts`
    let x0_px = ts.tx;
    let y0_px = ts.ty;
    let x1_px = ts.tx + sw as f32 * ts.sx;
    let y1_px = ts.ty + sh as f32 * ts.sy;

    let x0_ndc = (x0_px / dw as f32) * 2.0 - 1.0;
    let x1_ndc = (x1_px / dw as f32) * 2.0 - 1.0;
    let y0_ndc = 1.0 - (y0_px / dh as f32) * 2.0;
    let y1_ndc = 1.0 - (y1_px / dh as f32) * 2.0;

    let uniforms = Uniforms {
        rect: [x0_ndc, y0_ndc, x1_ndc, y1_ndc],
        params: [opacity.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
    };
    st.queue.write_buffer(&st.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

    let src_view = &st.textures.get(&key).unwrap().view;
    let bind_group = st.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rustmotion-blit-bg"),
        layout: &st.bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: st.uniform_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src_view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&st.sampler) },
        ],
    });

    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = st.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("rustmotion-blit-enc"),
    });
    {
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rustmotion-blit-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        rpass.set_pipeline(&st.pipeline);
        rpass.set_bind_group(0, &bind_group, &[]);
        rpass.draw(0..6, 0..1);
    }

    let rbuf = st.readback_buf.as_ref().unwrap();
    encoder.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture: target_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyBuffer {
            buffer: rbuf,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(dh),
            },
        },
        wgpu::Extent3d { width: dw, height: dh, depth_or_array_layers: 1 },
    );

    st.queue.submit(std::iter::once(encoder.finish()));

    let slice = rbuf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    st.device.poll(wgpu::Maintain::Wait);
    if rx.recv().ok().and_then(Result::ok).is_none() {
        return false;
    }

    let mapped = slice.get_mapped_range();
    let dst_data = dst.data_mut();
    let row_bytes = (dw * 4) as usize;
    let stride = padded_row as usize;
    for y in 0..dh as usize {
        dst_data[y * row_bytes..(y + 1) * row_bytes]
            .copy_from_slice(&mapped[y * stride..y * stride + row_bytes]);
    }
    drop(mapped);
    rbuf.unmap();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_subpixel_blit_renders_pixels() {
        if !is_available() {
            return;
        }
        let mut src_pm = Pixmap::new(16, 16).unwrap();
        src_pm.fill(tiny_skia::Color::from_rgba8(250, 204, 21, 255));
        let src = Arc::new(src_pm);
        let mut dst = Pixmap::new(32, 32).unwrap();
        let ok = blit_image_gpu(&mut dst, &src, Transform::from_row(1.5, 0.0, 0.0, 1.5, 4.25, 4.25), 1.0);
        assert!(ok, "GPU blit should succeed when adapter is available");
        let center = (16 * 32 + 16) * 4;
        assert!(dst.data()[center] > 200 && dst.data()[center + 3] == 255);
    }
}
