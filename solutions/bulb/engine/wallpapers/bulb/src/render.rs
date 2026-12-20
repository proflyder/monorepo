use crate::layout::{StageUniform, WaveUniform};
use wallpaper_engine::render::{bind, pipeline, uniform};
use wallpaper_engine::stage::Px;
use wgpu as w;

pub const TIDE: &str = include_str!("../../../../shaders/tide.wgsl");
pub const SPILL: &str = include_str!("../../../../shaders/spill.wgsl");
pub const STAGE: &str = include_str!("stage.wgsl");
pub const WAVE: &str = include_str!("wave.wgsl");
pub const DISC_VERTICES: u32 = 72;

pub struct Frame<'a> {
    pub size: (u32, u32),
    pub stage: StageUniform,
    pub tide: &'a [f32; 64],
    pub spill: Option<&'a [f32; 64]>,
    pub orb: Px,
    pub wave: &'a WaveUniform,
}

pub struct Renderer {
    background: w::RenderPipeline,
    vignette: w::RenderPipeline,
    spill: w::RenderPipeline,
    tide: w::RenderPipeline,
    wave: w::RenderPipeline,
    stage_buf: w::Buffer,
    tide_buf: w::Buffer,
    spill_buf: w::Buffer,
    wave_buf: w::Buffer,
    stage_bg: w::BindGroup,
    vignette_bg: w::BindGroup,
    tide_bg: w::BindGroup,
    spill_bg: w::BindGroup,
    wave_bg: w::BindGroup,
}

impl Renderer {
    #[must_use]
    pub fn new(device: &w::Device, format: w::TextureFormat) -> Self {
        let premul = Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let list = w::PrimitiveTopology::TriangleList;
        let background = pipeline(
            device,
            format,
            STAGE,
            "vs_main",
            "fs_background",
            None,
            list,
        );
        let vignette = pipeline(
            device,
            format,
            STAGE,
            "vs_main",
            "fs_vignette",
            premul,
            list,
        );
        let spill = pipeline(device, format, SPILL, "vs_main", "fs_main", premul, list);
        let tide = pipeline(device, format, TIDE, "vs_disc", "fs_main", premul, list);
        let wave = pipeline(device, format, WAVE, "vs_main", "fs_main", premul, list);
        let stage_buf = uniform(device, size_of::<StageUniform>() as u64, "stage");
        let tide_buf = uniform(device, 256, "tide");
        let spill_buf = uniform(device, 256, "spill");
        let wave_buf = uniform(device, size_of::<WaveUniform>() as u64, "wave");
        Self {
            stage_bg: bind(device, &background, &stage_buf),
            vignette_bg: bind(device, &vignette, &stage_buf),
            tide_bg: bind(device, &tide, &tide_buf),
            spill_bg: bind(device, &spill, &spill_buf),
            wave_bg: bind(device, &wave, &wave_buf),
            background,
            vignette,
            spill,
            tide,
            wave,
            stage_buf,
            tide_buf,
            spill_buf,
            wave_buf,
        }
    }

    pub fn draw(&self, queue: &w::Queue, pass: &mut w::RenderPass<'_>, frame: &Frame) {
        queue.write_buffer(&self.stage_buf, 0, bytemuck::bytes_of(&frame.stage));
        queue.write_buffer(&self.tide_buf, 0, bytemuck::cast_slice(frame.tide));
        if let Some(spill) = frame.spill {
            queue.write_buffer(&self.spill_buf, 0, bytemuck::cast_slice(spill));
        }
        queue.write_buffer(&self.wave_buf, 0, bytemuck::bytes_of(frame.wave));
        let (fw, fh) = (frame.size.0 as f32, frame.size.1 as f32);
        pass.set_pipeline(&self.background);
        pass.set_bind_group(0, &self.stage_bg, &[]);
        pass.draw(0..3, 0..1);
        if frame.spill.is_some() {
            pass.set_pipeline(&self.spill);
            pass.set_bind_group(0, &self.spill_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        let o = frame.orb;
        let x0 = o.x.max(0.);
        let y0 = o.y.max(0.);
        if o.w >= 1. && o.x + o.w <= fw + 0.5 && o.y + o.h <= fh + 0.5 {
            pass.set_viewport(o.x, o.y, o.w, o.h, 0., 1.);
            pass.set_scissor_rect(
                x0 as u32,
                y0 as u32,
                (o.w.min(fw - x0)) as u32,
                (o.h.min(fh - y0)) as u32,
            );
            pass.set_pipeline(&self.tide);
            pass.set_bind_group(0, &self.tide_bg, &[]);
            pass.draw(0..DISC_VERTICES, 0..1);
            pass.set_viewport(0., 0., fw, fh, 0., 1.);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
        pass.set_pipeline(&self.vignette);
        pass.set_bind_group(0, &self.vignette_bg, &[]);
        pass.draw(0..3, 0..1);
        let r = frame.wave.rect;
        let reach = 20. * frame.wave.params[0];
        let sx = (r[0] - reach).clamp(0., fw);
        let sy = (r[1] - reach).clamp(0., fh);
        let ex = (r[0] + r[2] + reach).clamp(0., fw);
        let ey = (r[1] + r[3] + reach).clamp(0., fh);
        if ex - sx >= 1. && ey - sy >= 1. {
            pass.set_scissor_rect(sx as u32, sy as u32, (ex - sx) as u32, (ey - sy) as u32);
            pass.set_pipeline(&self.wave);
            pass.set_bind_group(0, &self.wave_bg, &[]);
            pass.draw(0..3, 0..1);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
    }
}
