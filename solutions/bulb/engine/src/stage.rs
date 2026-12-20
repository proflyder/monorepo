use crate::config::Corner;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub dpr: f32,
}

impl Viewport {
    #[must_use]
    pub fn css(&self) -> (f32, f32) {
        (self.width as f32 / self.dpr, self.height as f32 / self.dpr)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Px {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[must_use]
pub fn panel_gap(v: Viewport) -> f32 {
    let (w, _) = v.css();
    (0.031 * w).clamp(24., 72.) * v.dpr
}

#[must_use]
pub fn place(corner: Corner, v: Viewport, gap: f32, size: (f32, f32)) -> (f32, f32) {
    let x = if corner.right() {
        v.width as f32 - gap - size.0
    } else {
        gap
    };
    let y = if corner.bottom() {
        v.height as f32 - gap - size.1
    } else {
        gap
    };
    (x, y)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PanelUniform {
    pub rect: [f32; 4],
    pub size: [f32; 2],
    pub opacity: f32,
    pub pulse: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_and_gap() {
        let v = Viewport {
            width: 1920,
            height: 1080,
            dpr: 1.,
        };
        assert_eq!(place(Corner::Tr, v, 60., (400., 300.)), (1460., 60.));
        assert_eq!(place(Corner::Bl, v, 60., (400., 300.)), (60., 720.));
        let wide = Viewport {
            width: 2560,
            height: 1440,
            dpr: 1.,
        };
        assert!((panel_gap(wide) - 72.).abs() < 0.01);
        let small = Viewport {
            width: 1000,
            height: 2000,
            dpr: 2.,
        };
        assert!((panel_gap(small) - 24. * 2.).abs() < 0.01);
    }
}
