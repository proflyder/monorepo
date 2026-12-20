use crate::layout::{StageUniform, WaveUniform};
use wallpaper_engine::render::ring::Uniform;
use wallpaper_engine::render::{bind, pipeline};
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
    stage_buf: Uniform,
    tide_buf: Uniform,
    spill_buf: Uniform,
    wave_buf: Uniform,
    stage_bg: Vec<w::BindGroup>,
    vignette_bg: Vec<w::BindGroup>,
    tide_bg: Vec<w::BindGroup>,
    spill_bg: Vec<w::BindGroup>,
    wave_bg: Vec<w::BindGroup>,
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
        let stage_buf = Uniform::new(device, size_of::<StageUniform>() as u64, "stage");
        let tide_buf = Uniform::new(device, 256, "tide");
        let spill_buf = Uniform::new(device, 256, "spill");
        let wave_buf = Uniform::new(device, size_of::<WaveUniform>() as u64, "wave");
        Self {
            stage_bg: stage_buf.bind(|b| bind(device, &background, b)),
            vignette_bg: stage_buf.bind(|b| bind(device, &vignette, b)),
            tide_bg: tide_buf.bind(|b| bind(device, &tide, b)),
            spill_bg: spill_buf.bind(|b| bind(device, &spill, b)),
            wave_bg: wave_buf.bind(|b| bind(device, &wave, b)),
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

    pub fn submitted(&self) {
        self.stage_buf.submitted();
        self.tide_buf.submitted();
        self.spill_buf.submitted();
        self.wave_buf.submitted();
    }

    pub fn draw(&mut self, queue: &w::Queue, pass: &mut w::RenderPass<'_>, frame: &Frame) {
        let stage = self
            .stage_buf
            .write(queue, bytemuck::bytes_of(&frame.stage));
        let tide = self.tide_buf.write(queue, bytemuck::cast_slice(frame.tide));
        let spill = frame
            .spill
            .map(|spill| self.spill_buf.write(queue, bytemuck::cast_slice(spill)));
        let wave = self.wave_buf.write(queue, bytemuck::bytes_of(frame.wave));
        let (fw, fh) = (frame.size.0 as f32, frame.size.1 as f32);
        pass.set_pipeline(&self.background);
        pass.set_bind_group(0, &self.stage_bg[stage], &[]);
        pass.draw(0..3, 0..1);
        if let Some(spill) = spill {
            pass.set_pipeline(&self.spill);
            pass.set_bind_group(0, &self.spill_bg[spill], &[]);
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
            pass.set_bind_group(0, &self.tide_bg[tide], &[]);
            pass.draw(0..DISC_VERTICES, 0..1);
            pass.set_viewport(0., 0., fw, fh, 0., 1.);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
        pass.set_pipeline(&self.vignette);
        pass.set_bind_group(0, &self.vignette_bg[stage], &[]);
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
            pass.set_bind_group(0, &self.wave_bg[wave], &[]);
            pass.draw(0..3, 0..1);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
    }
}
