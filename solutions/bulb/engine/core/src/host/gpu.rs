use wgpu as w;

pub struct Gpu {
    pub instance: w::Instance,
    pub adapter: w::Adapter,
    pub device: w::Device,
    pub queue: w::Queue,
}

#[cfg(windows)]
pub const DEFAULT_BACKENDS: w::Backends = w::Backends::DX12;
#[cfg(target_os = "macos")]
pub const DEFAULT_BACKENDS: w::Backends = w::Backends::METAL;
#[cfg(not(any(windows, target_os = "macos")))]
pub const DEFAULT_BACKENDS: w::Backends = w::Backends::PRIMARY;

#[must_use]
pub fn instance() -> w::Instance {
    let mut desc = w::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = w::Backends::from_env().unwrap_or(DEFAULT_BACKENDS);
    w::Instance::new(desc)
}

pub async fn open(instance: w::Instance, surface: Option<&w::Surface<'_>>) -> anyhow::Result<Gpu> {
    let adapter = instance
        .request_adapter(&w::RequestAdapterOptions {
            power_preference: w::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: surface,
            apply_limit_buckets: false,
        })
        .await?;
    let (device, queue) = adapter
        .request_device(&w::DeviceDescriptor {
            label: Some("bulb-engine"),
            required_features: features(&adapter),
            required_limits: w::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: w::MemoryHints::MemoryUsage,
            ..w::DeviceDescriptor::default()
        })
        .await?;
    Ok(Gpu {
        instance,
        adapter,
        device,
        queue,
    })
}

fn features(adapter: &w::Adapter) -> w::Features {
    let unified = adapter.get_info().backend == w::Backend::Metal;
    if unified {
        adapter.features()
            & (w::Features::MAPPABLE_PRIMARY_BUFFERS | crate::render::probe::STORAGE_READ)
    } else {
        w::Features::empty()
    }
}
