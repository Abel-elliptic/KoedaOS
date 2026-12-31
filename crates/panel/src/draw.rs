use ab_glyph::{point, Font as _, FontRef, Glyph, ScaleFont};

const FONT: &str = "/usr/share/fonts/truetype/bizud-gothic/BIZUDPGothic-Regular.ttf";

pub struct Canvas {
    pub w: u32,
    pub h: u32,
    px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: u32, h: u32, color: u32) -> Self {
        let c = color.to_le_bytes();
        let px = [c[0], c[1], c[2], 0xff].repeat((w * h) as usize);
        Self { w, h, px }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.px
    }
    /// 横の範囲を、上下いっぱいに塗る。
    pub fn fill(&mut self, from: u32, to: u32, color: u32) {
        let c = color.to_le_bytes();
        let (a, b) = (from.min(self.w) as usize * 4, to.min(self.w) as usize * 4);
        for row in self.px.chunks_exact_mut(self.w as usize * 4) {
            for p in row[a..b.max(a)].as_chunks_mut::<4>().0 {
                p[..3].copy_from_slice(&c[..3]);
            }
        }
    }
    fn blend(&mut self, x: i32, y: i32, color: u32, a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        let c = color.to_le_bytes();
        let a = a.clamp(0.0, 1.0);
        for (p, c) in self.px[i..i + 3].iter_mut().zip(c) {
            *p = (*p as f32 * (1.0 - a) + c as f32 * a).round() as u8;
        }
    }
}

pub struct Font(FontRef<'static>);

impl Font {
    pub fn load() -> Result<Self, Box<dyn std::error::Error>> {
        // 終了まで使うので解放しない。ファイルの写しなので、他と共有でき、いつでも捨てられる
        let f = std::fs::File::open(FONT)?;
        let len = f.metadata()?.len() as usize;
        // SAFETY: 読み取り専用のシステム領域にあり、実行中に書き換わらない
        let data: &'static [u8] = unsafe {
            let p = rustix::mm::mmap(std::ptr::null_mut(), len, rustix::mm::ProtFlags::READ, rustix::mm::MapFlags::PRIVATE, &f, 0)?;
            std::slice::from_raw_parts(p.cast(), len)
        };
        Ok(Self(FontRef::try_from_slice(data)?))
    }

    fn layout(&self, text: &str, px: f32) -> (Vec<Glyph>, f32) {
        let f = self.0.as_scaled(px);
        let mut x = 0.0;
        let g = text
            .chars()
            .map(|c| {
                let id = f.glyph_id(c);
                let g = id.with_scale_and_position(px, point(x, 0.0));
                x += f.h_advance(id);
                g
            })
            .collect();
        (g, x)
    }

    pub fn width(&self, text: &str, px: f32) -> f32 {
        self.layout(text, px).1
    }

    pub fn baseline(&self, px: f32, h: f32) -> f32 {
        let f = self.0.as_scaled(px);
        ((h + f.ascent() + f.descent()) / 2.0).round()
    }

    pub fn draw(&self, c: &mut Canvas, text: &str, px: f32, x: f32, base: f32, color: u32) {
        for mut g in self.layout(text, px).0 {
            g.position.x += x;
            g.position.y += base;
            if let Some(o) = self.0.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, a| c.blend(b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, color, a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_outside_is_ignored() {
        let mut c = Canvas::new(2, 2, 0);
        c.blend(-1, 0, 0xffffff, 1.0);
        c.blend(2, 5, 0xffffff, 1.0);
        assert!(c.bytes().chunks(4).all(|p| p == [0, 0, 0, 255]));
        c.blend(1, 1, 0x112233, 1.0);
        assert_eq!(&c.bytes()[12..15], &[0x33, 0x22, 0x11]);
    }
}
