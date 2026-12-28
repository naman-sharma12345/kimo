//! Optional Deep Glow accelerator. Keep all passes for a frame on the
//! adapter. Only the bright pass goes up and the final RGB sum comes back.
use super::gpu_impl::{open, readback, storage_init};
use std::sync::{Mutex, OnceLock};
use wgpu::{util::DeviceExt, BufferUsages as U};

struct Context {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    name: String,
}

// Bound device allocations to one frame. A busy adapter must not silently
// alternate CPU and GPU rounding on successive frames of the same shot.
static SLOT: Mutex<()> = Mutex::new(());
static GPU: OnceLock<Result<Context, String>> = OnceLock::new();
static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Context {
    fn new() -> Result<Self, String> {
        let (device, queue, name) = open(false)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Deep Glow RGB"),
            source: wgpu::ShaderSource::Wgsl(include_str!("deep.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Deep Glow RGB"),
            layout: None,
            module: &shader,
            entry_point: Some("convolve"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            name,
        })
    }
}

/// Diagnostics for the actual effect. Reading them never opens a device.
pub fn status() -> serde_json::Value {
    let (name, error) = match GPU.get() {
        Some(Ok(g)) => (Some(&g.name), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    serde_json::json!({"enabled":std::env::var("KIMO_GPU_GLOW").as_deref()==Ok("1"),
        "backend":name,"initialization_error":error,"completed":RUNS.load(std::sync::atomic::Ordering::Relaxed)})
}

pub(crate) fn accumulate(
    bp: &[f32],
    w: usize,
    h: usize,
    components: &[(f32, f32)],
    tints: &[[f32; 3]],
    scale: f32,
) -> Result<Vec<f32>, String> {
    crate::guard::check();
    let n = bp.len();
    // Limit the cost per dispatch to avoid long, uninterruptible GPU work.
    // Extreme radii stay on the CPU. Storage bindings are limited per device.
    if w == 0
        || h == 0
        || w > 65535
        || h > 65535
        || components.iter().any(|(sigma, _)| sigma * scale > 64.)
    {
        return Err("unsupported GPU glow extent or radius".into());
    }
    let _slot = loop {
        match SLOT.try_lock() {
            Ok(slot) => break slot,
            Err(std::sync::TryLockError::Poisoned(err)) => break err.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                crate::guard::check();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    };
    let ctx = GPU
        .get_or_init(Context::new)
        .as_ref()
        .map_err(Clone::clone)?;
    let d = &ctx.device;
    let size = std::mem::size_of_val(bp) as u64;
    if size > d.limits().max_storage_buffer_binding_size as u64 || size > d.limits().max_buffer_size
    {
        return Err("GPU glow frame exceeds binding limits".into());
    }
    let input = storage_init(d, "Glow bright pass", bp, U::empty());
    let allocate = |label, usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let temp = allocate("Glow row scratch", U::STORAGE);
    let sum = allocate("Glow RGB sum", U::STORAGE | U::COPY_SRC | U::COPY_DST);
    let layout = ctx.pipeline.get_bind_group_layout(0);
    let mut encoder = d.create_command_encoder(&Default::default());
    encoder.clear_buffer(&sum, 0, None);
    for (&(sigma, weight), tint) in components.iter().zip(tints) {
        crate::guard::check();
        let kernel = crate::glow::gaussian_kernel_1d(sigma * scale);
        let taps = storage_init(d, "Glow taps", &kernel, U::empty());
        for (axis, src, dst) in [(0u32, &input, &temp), (1, &temp, &sum)] {
            let params = [
                w as u32,
                h as u32,
                (kernel.len() / 2) as u32,
                axis,
                tint[0].to_bits(),
                tint[1].to_bits(),
                tint[2].to_bits(),
                weight.to_bits(),
            ];
            let uniform = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Glow axis and tint"),
                usage: U::UNIFORM,
                contents: &params.map(u32::to_le_bytes).concat(),
            });
            let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Glow pass"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: src.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: taps.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: dst.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&ctx.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((w as u32).div_ceil(16), (h as u32).div_ceil(8), 1);
        }
    }
    ctx.queue.submit([encoder.finish()]);
    let data = readback(d, &ctx.queue, &sum, n)?;
    RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(data)
}
