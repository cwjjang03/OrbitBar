use crate::{dock::Pin, wide};
use ab_glyph::{point, Font, FontArc, FontVec, ScaleFont, VariableFont};
use std::{cell::RefCell, collections::HashMap, path::Path, ptr};
use tiny_skia::{
    Color, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, PremultipliedColorU8,
    Stroke, Transform,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{Shell::SHDefExtractIconW, WindowsAndMessaging::*},
};

pub const TOP_HEIGHT: i32 = 32;
pub const TOP_TINT: u32 = 0xed000000;
pub const WHITE: u32 = 0xfff6f6f6;
pub const DIM: u32 = 0xffdadada;
pub const SUB: u32 = 0xffc2c2c2;
pub const MINT: u32 = 0xff90e5c5;
pub const BLUE: u32 = 0xffdadada;
pub const WARN: u32 = 0xffffca8b;
pub const RED: u32 = 0xffff9f9b;
pub const TILE: u32 = 0x10ffffff;
pub const HIGH: u32 = 0x26ffffff;
pub const LINE: u32 = 0x20ffffff;
pub const TONES: [u32; 4] = [MINT, WARN, RED, SUB];

pub struct Fonts {
    normal: FontArc,
    bold: FontArc,
    icons: FontArc,
}
impl Fonts {
    pub fn new() -> Self {
        let f = |weight| {
            let mut v =
                FontVec::try_from_vec(include_bytes!("../assets/PretendardVariable.ttf").to_vec())
                    .unwrap();
            v.set_variation(b"wght", weight);
            FontArc::new(v)
        };
        let normal = f(500.);
        let bold = f(660.);
        let icons = ["SegoeIcons.ttf", "segmdl2.ttf"]
            .iter()
            .find_map(|p| {
                std::fs::read(Path::new(r"C:\Windows\Fonts").join(p))
                    .ok()
                    .and_then(|v| FontArc::try_from_vec(v).ok())
            })
            .unwrap_or_else(|| normal.clone());
        Self {
            normal,
            bold,
            icons,
        }
    }
}
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub fn r(x: i32, y: i32, w: i32, h: i32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn hit(self, (x, y): (i32, i32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn center(self) -> i32 {
        self.x + self.w / 2
    }
    pub fn inset(self, n: i32) -> R {
        r(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
    pub fn physical(self, scale: f32) -> Self {
        let f = |n: i32| (n as f32 * scale).round() as i32;
        r(f(self.x), f(self.y), f(self.w), f(self.h))
    }
}
// Downsampling a 256 px icon to 55 px needs more than a fixed 4x4 texture
// sample. Filter premultiplied channels together to preserve edge coverage.
fn resample_icon(src: &Pixmap, w: u32, h: u32) -> Pixmap {
    use image::{
        imageops::{resize, FilterType},
        ImageBuffer, Rgba,
    };
    let input =
        ImageBuffer::<Rgba<u8>, _>::from_raw(src.width(), src.height(), src.data()).unwrap();
    let mut pixels = resize(&input, w, h, FilterType::Lanczos3).into_raw();
    // Lanczos has negative lobes. Clamp any overshoot before compositing.
    for p in pixels.chunks_exact_mut(4) {
        let alpha = p[3];
        for c in &mut p[..3] {
            *c = (*c).min(alpha);
        }
    }
    Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(w, h).unwrap()).unwrap()
}

pub struct IconImage {
    source: Pixmap,
    sizes: RefCell<HashMap<(u32, u32), Pixmap>>,
}
impl From<Pixmap> for IconImage {
    fn from(source: Pixmap) -> Self {
        Self {
            source,
            sizes: RefCell::default(),
        }
    }
}

pub struct Canvas<'a> {
    pub pix: Pixmap,
    pub scale: f32,
    pub w: i32,
    pub h: i32,
    fonts: &'a Fonts,
}
fn color(c: u32) -> Color {
    Color::from_rgba8((c >> 16) as _, (c >> 8) as _, c as _, (c >> 24) as _)
}
impl<'a> Canvas<'a> {
    pub fn new(fonts: &'a Fonts, w: i32, h: i32, s: f32) -> Self {
        let a = r(0, 0, w, h).physical(s);
        Self {
            pix: Pixmap::new(a.w as u32, a.h as u32).unwrap(),
            scale: s,
            w,
            h,
            fonts,
        }
    }
    pub fn rect(&mut self, b: R, radius: i32, c: u32) {
        if b.w <= 0 || b.h <= 0 {
            return;
        }
        let (x, y, w, h) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
        let mut p = Paint::default();
        p.set_color(color(c));
        p.anti_alias = true;
        let t = Transform::from_scale(self.scale, self.scale);
        if radius <= 0 {
            self.pix
                .fill_rect(tiny_skia::Rect::from_xywh(x, y, w, h).unwrap(), &p, t, None);
            return;
        }
        let path = Self::rounded(x, y, w, h, radius as f32);
        self.pix
            .fill_path(&path, &p, tiny_skia::FillRule::Winding, t, None);
    }
    fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32) -> tiny_skia::Path {
        let q = radius.min(w / 2.).min(h / 2.);
        let k = q * 0.447715;
        let mut a = PathBuilder::new();
        a.move_to(x + q, y);
        a.line_to(x + w - q, y);
        a.cubic_to(x + w - k, y, x + w, y + k, x + w, y + q);
        a.line_to(x + w, y + h - q);
        a.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - q, y + h);
        a.line_to(x + q, y + h);
        a.cubic_to(x + k, y + h, x, y + h - k, x, y + h - q);
        a.line_to(x, y + q);
        a.cubic_to(x, y + k, x + k, y, x + q, y);
        a.close();
        a.finish().unwrap()
    }

    pub fn dock_glass(&mut self, transparency: u8) {
        use tiny_skia::{FillRule, GradientStop, LinearGradient, Point, SpreadMode};
        // Draw in physical pixels so the hairlines stay aligned at fractional DPI.
        let (w, h) = (self.pix.width() as f32, self.pix.height() as f32);
        let radius = 16. * self.scale;
        let outline = |d| Self::rounded(d, d, w - 2. * d, h - 2. * d, radius - d);
        let gradient = |stops: &[(f32, u32)]| Paint {
            shader: LinearGradient::new(
                Point::from_xy(0., 0.),
                Point::from_xy(0., h),
                stops
                    .iter()
                    .map(|&(at, c)| GradientStop::new(at, color(c)))
                    .collect(),
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap(),
            ..Paint::default()
        };
        // Only the glass has a variable alpha. The reflected edge, app icons
        // and running indicators retain their own contrast on light and dark backgrounds.
        let alpha = (u32::from(100u8.saturating_sub(transparency)) * 255 + 50) / 100;
        let tint = |gray: u32, extra: u32| ((alpha + extra).min(255) << 24) | (gray * 0x010101);
        let body = gradient(&[
            (0., tint(124, 15)),
            (0.12, tint(44, 0)),
            (0.32, tint(22, 0)),
            (0.76, tint(16, 0)),
            (1., tint(6, 12)),
        ]);
        let t = Transform::identity();
        self.pix
            .fill_path(&outline(1.), &body, FillRule::Winding, t, None);
        // The two one-pixel contours provide contrast on both white and black.
        let hairline = Stroke {
            width: 1.,
            ..Stroke::default()
        };
        let shade = gradient(&[(0., 0x24000000), (1., 0x52000000)]);
        let glint = gradient(&[
            (0., 0x99ffffff),
            (0.26, 0x45ffffff),
            (0.78, 0x26ffffff),
            (1., 0x50ffffff),
        ]);
        self.pix
            .stroke_path(&outline(0.5), &shade, &hairline, t, None);
        self.pix
            .stroke_path(&outline(1.5), &glint, &hairline, t, None);
    }
    pub fn line(&mut self, pts: &[(f32, f32)], width: f32, c: u32) {
        if pts.len() < 2 {
            return;
        }
        let mut path = PathBuilder::new();
        path.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            path.line_to(x, y)
        }
        let mut p = Paint::default();
        p.set_color(color(c));
        if let Some(path) = path.finish() {
            self.pix.stroke_path(
                &path,
                &p,
                &Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                },
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }
    pub fn image(&mut self, img: &IconImage, b: R) {
        let d = b.physical(self.scale);
        if d.w <= 0 || d.h <= 0 {
            return;
        }
        let size = (d.w as u32, d.h as u32);
        let mut cache = img.sizes.borrow_mut();
        let pixels = if size == (img.source.width(), img.source.height()) {
            &img.source
        } else {
            // Hover animates through 15 sizes per DPI. Bound old DPI entries.
            if cache.len() >= 16 && !cache.contains_key(&size) {
                cache.clear();
            }
            cache
                .entry(size)
                .or_insert_with(|| resample_icon(&img.source, size.0, size.1))
        };
        // Already at physical pixel size. Keep the blit at 1:1.
        self.pix.draw_pixmap(
            d.x,
            d.y,
            pixels.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        )
    }
    pub fn txt(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 0, false)
    }
    pub fn mid(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 1, false)
    }
    pub fn right(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 2, false)
    }
    pub fn title(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 0, true)
    }
    pub fn center_title(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 1, true)
    }
    pub fn right_title(&mut self, b: R, text: &str, size: i32, c: u32) {
        self.text(b, text, size, c, 2, true)
    }
    pub fn icon(&mut self, b: R, id: u32, size: i32, c: u32) {
        if let Some(ch) = char::from_u32(id) {
            self.text(b, &ch.to_string(), size, c, 3, false)
        }
    }
    fn text(&mut self, b: R, text: &str, size: i32, c: u32, align: i32, bold: bool) {
        if b.w <= 0 {
            return;
        }
        let f = if align == 3 {
            &self.fonts.icons
        } else if bold {
            &self.fonts.bold
        } else {
            &self.fonts.normal
        };
        let scale =
            size as f32 * self.scale * f.height_unscaled() / f.units_per_em().unwrap_or(1000.);
        let font = f.as_scaled(scale);
        let b = b.physical(self.scale);
        let mut glyphs = Vec::new();
        let mut width = 0.;
        let mut prev = None;
        for ch in text.chars().filter(|c| !c.is_control()) {
            let id = font.glyph_id(ch);
            if let Some(p) = prev {
                width += font.kern(p, id)
            }
            prev = Some(id);
            let adv = font.h_advance(id);
            if width + adv > b.w as f32 + 0.5 {
                let ell = font.glyph_id('…');
                let size = font.h_advance(ell);
                while width + size > b.w as f32 {
                    if let Some((_, at)) = glyphs.pop() {
                        width = at
                    } else {
                        break;
                    }
                }
                glyphs.push((ell, width));
                width += size;
                break;
            }
            glyphs.push((id, width));
            width += adv;
        }
        let x = b.x as f32
            + match align {
                1 | 3 => (b.w as f32 - width) / 2.,
                2 => b.w as f32 - width,
                _ => 0.,
            };
        let y = (b.y as f32 + (b.h as f32 - font.height()) / 2. + font.ascent()).round();
        let pw = self.pix.width() as i32;
        let ph = self.pix.height() as i32;
        let pixels = self.pix.pixels_mut();
        let rgb = color(c).to_color_u8();
        // Keep small light glyphs legible over light wallpaper without tinting the glass.
        if rgb.green() >= 155 {
            for &(id, dx) in &glyphs {
                if let Some(out) =
                    font.outline_glyph(id.with_scale_and_position(scale, point(x + dx, y)))
                {
                    let bb = out.px_bounds();
                    out.draw(|i, j, v| {
                        let a = i as i32 + bb.min.x as i32;
                        let b = j as i32 + bb.min.y as i32;
                        let strength = v.clamp(0., 1.);
                        if strength == 0. {
                            return;
                        }
                        for (dx, dy, weight) in [
                            (0, 1, 70.),
                            (-1, 1, 33.),
                            (1, 1, 33.),
                            (0, 2, 28.),
                            (-1, 0, 26.),
                            (1, 0, 26.),
                            (0, -1, 20.),
                        ] {
                            let (x, y) = (a + dx, b + dy);
                            if x < 0 || x >= pw || y < 0 || y >= ph {
                                continue;
                            }
                            let p = &mut pixels[(y * pw + x) as usize];
                            let alpha = (strength * weight) as u32;
                            let mul = |n: u8| ((n as u32 * (255 - alpha) + 127) / 255) as u8;
                            *p = PremultipliedColorU8::from_rgba(
                                mul(p.red()),
                                mul(p.green()),
                                mul(p.blue()),
                                mul(p.alpha()) + alpha as u8,
                            )
                            .unwrap_or(*p);
                        }
                    });
                }
            }
        }
        for (id, dx) in glyphs {
            if let Some(out) =
                font.outline_glyph(id.with_scale_and_position(scale, point(x + dx, y)))
            {
                let bb = out.px_bounds();
                out.draw(|i, j, v| {
                    let x = i as i32 + bb.min.x as i32;
                    let y = j as i32 + bb.min.y as i32;
                    if x < 0 || x >= pw || y < 0 || y >= ph {
                        return;
                    }
                    let px = &mut pixels[(y * pw + x) as usize];
                    let a = (v.clamp(0., 1.) * rgb.alpha() as f32 + 0.5) as u32;
                    let mix =
                        |s: u8, d: u8| ((s as u32 * a + d as u32 * (255 - a) + 127) / 255) as u8;
                    *px = PremultipliedColorU8::from_rgba(
                        mix(rgb.red(), px.red()),
                        mix(rgb.green(), px.green()),
                        mix(rgb.blue(), px.blue()),
                        mix(255, px.alpha()),
                    )
                    .unwrap_or(*px);
                });
            }
        }
    }
}
// Cache a soft silhouette per application. No desktop pixels are sampled.
pub fn shadow(icon: &Pixmap) -> Pixmap {
    let mut mask = image::GrayImage::new(88, 88);
    let reduced = resample_icon(icon, 64, 64);
    for y in 0..64 {
        for x in 0..64 {
            let alpha = reduced.pixel(x, y).unwrap().alpha();
            mask.put_pixel(
                x + 12,
                y + 12,
                image::Luma([((alpha as u32 * 105) / 255) as u8]),
            );
        }
    }
    let mask = image::imageops::blur(&mask, 3.4);
    let mut pix = Pixmap::new(88, 88).unwrap();
    for (p, v) in pix.pixels_mut().iter_mut().zip(mask.as_raw()) {
        *p = PremultipliedColorU8::from_rgba(0, 0, 0, *v).unwrap();
    }
    pix
}
pub fn rgba(bytes: &[u8], w: u32, h: u32, gray: bool) -> Option<Pixmap> {
    let mut p = Pixmap::new(w, h)?;
    for (rgb, pixel) in bytes.chunks_exact(4).zip(p.pixels_mut()) {
        let mut c = [rgb[0], rgb[1], rgb[2]];
        if gray {
            let g = (c[0] as u32 * 30 + c[1] as u32 * 59 + c[2] as u32 * 11) / 100;
            // Lift dark monochrome tray artwork on the black bar without
            // changing the colored originals in the expanded tray.
            c = [(52 + (g * 203 + 127) / 255) as u8; 3]
        }
        *pixel = tiny_skia::ColorU8::from_rgba(c[0], c[1], c[2], rgb[3]).premultiply();
    }
    Some(p)
}
pub unsafe fn dib(w: i32, h: i32, bits: &mut *mut std::ffi::c_void) -> HBITMAP {
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    CreateDIBSection(
        ptr::null_mut(),
        &info,
        DIB_RGB_COLORS,
        bits,
        ptr::null_mut(),
        0,
    )
}
pub fn manager_icon() -> Pixmap {
    let mut pix = Pixmap::new(128, 128).unwrap();
    let mut fill = |b: R, rad: i32, col: u32| {
        let mut paint = Paint::default();
        paint.set_color(color(col));
        pix.fill_path(
            &Canvas::rounded(b.x as f32, b.y as f32, b.w as f32, b.h as f32, rad as f32),
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::from_scale(2., 2.),
            None,
        );
    };
    fill(r(2, 2, 60, 60), 15, MINT);
    fill(r(4, 4, 56, 56), 13, 0xff152523);
    for (i, height) in [15, 28, 21, 35].into_iter().enumerate() {
        fill(
            r(13 + i as i32 * 10, 48 - height, 7, height),
            3,
            if i == 3 { WHITE } else { MINT },
        );
    }
    pix
}

pub fn app_icon(dir: &Path, pin: &Pin) -> Option<Pixmap> {
    if pin.process == "orbitbar" && pin.arguments.as_deref() == Some(crate::manager::ARG) {
        return Some(manager_icon());
    }
    let cached = dir.join("icons").join(format!("{}.png", pin.key));
    for src in std::iter::once(cached).chain(pin.icon_path.iter().map(std::path::PathBuf::from)) {
        if src.extension().is_some_and(|x| x == "png" || x == "ico") {
            if let Ok(im) = image::open(src) {
                let c = im.to_rgba8();
                return rgba(c.as_raw(), c.width(), c.height(), false);
            }
        }
    }
    extract_icon(
        pin.icon_path
            .iter()
            .chain([&pin.target])
            .chain(pin.shortcut.iter())
            .map(String::as_str),
        [256, 96],
    )
}

pub fn exe_icon(path: &str) -> Option<Pixmap> {
    extract_icon([path], [48, 32])
}

fn extract_icon<'a>(paths: impl IntoIterator<Item = &'a str>, sizes: [u32; 2]) -> Option<Pixmap> {
    unsafe {
        let mut icon = ptr::null_mut();
        let mut side = 0;
        'paths: for path in paths {
            let path = wide(path);
            for requested in sizes {
                SHDefExtractIconW(path.as_ptr(), 0, 0, &mut icon, ptr::null_mut(), requested);
                if !icon.is_null() {
                    side = requested as i32;
                    break 'paths;
                }
            }
        }
        if icon.is_null() {
            return None;
        }
        let mut bits = ptr::null_mut();
        let bmp = dib(side, side, &mut bits);
        if bmp.is_null() {
            DestroyIcon(icon);
            return None;
        }
        let dc = CreateCompatibleDC(ptr::null_mut());
        let prev = SelectObject(dc, bmp);
        let mut out = Pixmap::new(side as u32, side as u32).unwrap();
        let bytes = out.data().len();
        ptr::write_bytes(bits, 0, bytes);
        DrawIconEx(dc, 0, 0, icon, side, side, 0, ptr::null_mut(), DI_NORMAL);
        GdiFlush();
        for (d, s) in out
            .data_mut()
            .chunks_exact_mut(4)
            .zip(std::slice::from_raw_parts(bits as *const u8, bytes).chunks_exact(4))
        {
            let a = s[3].max(s[0]).max(s[1]).max(s[2]);
            d.copy_from_slice(&[s[2], s[1], s[0], a]);
        }
        SelectObject(dc, prev);
        DeleteObject(bmp);
        DeleteDC(dc);
        DestroyIcon(icon);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minification_averages_transparency_at_dock_and_tray_sizes() {
        // A one-pixel red/transparent checker should become uniform 50% red.
        // Hidden green in the transparent pixels must never leak into edges.
        let mut src = Vec::new();
        for y in 0..256 {
            for x in 0..256 {
                src.extend(if (x + y) % 2 == 0 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 0]
                });
            }
        }
        let img = rgba(&src, 256, 256, false).unwrap();
        for size in [20, 28, 44, 55, 73, 88, 116] {
            let small = resample_icon(&img, size, size);
            for y in 1..size - 1 {
                for x in 1..size - 1 {
                    let p = small.pixel(x, y).unwrap();
                    assert!(p.alpha().abs_diff(128) <= 2);
                    assert_eq!((p.red(), p.green(), p.blue()), (p.alpha(), 0, 0));
                }
            }
        }
    }

    #[test]
    fn hover_and_dpi_changes_resample_from_source_and_reuse_sizes() {
        let fonts = Fonts::new();
        let mut src = Pixmap::new(256, 256).unwrap();
        for y in 0..256 {
            src.pixels_mut()[256 * y..256 * y + y]
                .fill(PremultipliedColorU8::from_rgba(255, 255, 255, 255).unwrap());
        }
        let icon = IconImage::from(src);
        for scale in [1.25, 2., 1.] {
            for n in [44, 58, 44] {
                let mut canvas = Canvas::new(&fonts, n, n, scale);
                canvas.image(&icon, r(0, 0, n, n));
                let w = canvas.pix.width();
                let mid = canvas.pix.pixel(w / 2, w / 2).unwrap();
                assert!((50..180).contains(&mid.alpha()), "diagonal {w}px");
                assert_eq!(canvas.pix.data(), resample_icon(&icon.source, w, w).data());
            }
        }
        assert_eq!(icon.sizes.borrow().len(), 6);
    }
}
