use super::*;

impl Renderer {
    pub fn benchmark(&self) -> Result<()> {
        if !self
            .device
            .features()
            .contains(w::Features::TIMESTAMP_QUERY)
        {
            return Err("GPU timestamps unsupported".into());
        }
        let device = &self.device;
        const COUNT: u32 = 160;
        const BYTES: u64 = COUNT as u64 * 16;
        let timers = device.create_query_set(&w::QuerySetDescriptor {
            label: None,
            ty: w::QueryType::Timestamp,
            count: COUNT * 2,
        });
        let staging = device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: BYTES,
            usage: w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let output = device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: BYTES,
            usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for width in [2560, 3840, 7680, 15360] {
            let height = width * 9 / 16;
            if width > device.limits().max_texture_dimension_2d {
                println!("unsupported {width}");
                continue;
            }
            let target = device.create_texture(&w::TextureDescriptor {
                label: None,
                size: w::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: self.config.format,
                usage: w::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            for i in 0..COUNT {
                let values = bulb::study((i % 120) as f32 / 10., 16. / 9.);
                let mut enc = device.create_command_encoder(&Default::default());
                self.draw_scene(
                    &values,
                    &view,
                    &mut enc,
                    Some((&timers, i * 2, PhysicalSize::new(width, height))),
                );
                self.queue.submit([enc.finish()]);
            }
            let mut enc = device.create_command_encoder(&Default::default());
            enc.resolve_query_set(&timers, 0..2 * COUNT, &staging, 0);
            enc.copy_buffer_to_buffer(&staging, 0, &output, 0, BYTES);
            self.queue.submit([enc.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            output
                .slice(..)
                .map_async(w::MapMode::Read, move |res| tx.send(res).unwrap());
            let _ = device.poll(w::Maintain::Wait);
            rx.recv()??;
            let mapped = output.slice(..).get_mapped_range();
            let values: &[u64] = bytemuck::cast_slice(&mapped);
            let mut durations: Vec<f64> = values
                .as_chunks::<2>().0.iter()
                .skip(40)
                .map(|t| {
                    t[1].saturating_sub(t[0]) as f64
                        * self.queue.get_timestamp_period() as f64
                        * 1e-6
                })
                .collect();
            if durations.contains(&0.) {
                return Err("Invalid timestamp".into());
            }
            durations.sort_by(f64::total_cmp);
            println!(
                "{width}x{height} GPU ms, 120 samples: p50 {:.4} p95 {:.4} p99 {:.4} max {:.4}",
                durations[59], durations[113], durations[118], durations[119]
            );
            drop(mapped);
            output.unmap();
            drop(view);
            drop(target);
            let _ = device.poll(w::Maintain::Wait);
        }
        Ok(())
    }
}
