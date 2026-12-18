pub mod gpu;
#[cfg(windows)]
pub mod loopback;
#[cfg(windows)]
pub mod metadata;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub enum Material {
    Tide,
    Ribbon,
}
pub struct Layer {
    vertices: u32,
    pipeline: wgpu::RenderPipeline,
    data: wgpu::Buffer,
    bindings: wgpu::BindGroup,
}
impl Layer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        material: Material,
    ) -> Result<Self> {
        if !matches!(
            format,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
        ) {
            return Err("Expected SDR UNORM target".into());
        }
        let src = match material {
            Material::Tide => include_str!("../../shaders/tide.wgsl"),
            Material::Ribbon => include_str!("../../shaders/ribbon.wgsl"),
        };
        let pipeline = gpu::pipeline(device, format, src);
        let data = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bulb"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: data.as_entire_binding(),
            }],
        });
        Ok(Self {
            vertices: if matches!(material, Material::Tide) {
                72
            } else {
                3
            },
            pipeline,
            data,
            bindings,
        })
    }
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        values: &[f32; 64],
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        queue.write_buffer(&self.data, 0, bytemuck::cast_slice(values));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Bulb"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..self.vertices, 0..1)
    }
}
#[test]
fn overlay() -> Result<()> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&Default::default())).ok_or("Missing GPU")?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default(), None))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 512,
            height: 256,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let view = tex.create_view(&Default::default());
    for (material, load) in [
        (
            Material::Tide,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        ),
        (Material::Ribbon, wgpu::LoadOp::Load),
    ] {
        Layer::new(&device, format, material)?.encode(
            &queue,
            &mut encoder,
            &view,
            &bulb::study(2.78, 2.),
            load,
        );
    }
    queue.submit([encoder.finish()]);
    device.poll(wgpu::Maintain::Wait);
    Ok(())
}
