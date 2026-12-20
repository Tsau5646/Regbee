//! Regenerates the icons in assets/icon from the logo drawn by the app (src/gui/style.rs), so
//! that they always match it. The egui shapes are tessellated, then filled by a small software
//! rasterizer (supersampled), without any window or GPU.
//!
//!     cargo run --release --manifest-path tools/icons/Cargo.toml
//!
//! Output: regbee-<size>.png (free-standing logo, Windows and Linux), regbee.ico (Windows),
//! Regbee.icns and regbee-macos-512.png (logo on a rounded square, as macOS expects).
#![allow(dead_code, unused)]

#[path = "../../../src/gui/style.rs"]
mod style;
#[path = "../../../src/gui/aqua.rs"]
mod aqua;

use egui::{epaint::Primitive, pos2, vec2, Color32, CornerRadius, Rect, Stroke, StrokeKind};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The logo alone, transparent around it.
    Free,
    /// The logo on a rounded square (macOS app icon).
    Tile,
}

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon");
    std::fs::create_dir_all(&dir).unwrap();
    let mut cache: HashMap<(u32, bool), Vec<u8>> = HashMap::new();
    let mut get = |s: u32, kind: Kind| cache.entry((s, kind == Kind::Tile)).or_insert_with(|| render(s, kind)).clone();

    for s in [16, 24, 32, 48, 64, 128, 256, 512] {
        std::fs::write(dir.join(format!("regbee-{s}.png")), png_bytes(s, &get(s, Kind::Free))).unwrap();
    }
    std::fs::write(dir.join("regbee-macos-512.png"), png_bytes(512, &get(512, Kind::Tile))).unwrap();

    let ico: Vec<(u32, Vec<u8>)> = [16, 24, 32, 48, 64, 128, 256].into_iter().map(|s| (s, get(s, Kind::Free))).collect();
    std::fs::write(dir.join("regbee.ico"), ico_bytes(&ico)).unwrap();

    // icns types: PNG data per size, @2x variants included
    let types: [(&[u8; 4], u32); 10] = [
        (b"icp4", 16),
        (b"ic11", 32),
        (b"icp5", 32),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic13", 256),
        (b"ic08", 256),
        (b"ic14", 512),
        (b"ic09", 512),
        (b"ic10", 1024),
    ];
    let entries: Vec<([u8; 4], Vec<u8>)> = types.iter().map(|(t, s)| (**t, png_bytes(*s, &get(*s, Kind::Tile)))).collect();
    std::fs::write(dir.join("Regbee.icns"), icns_bytes(&entries)).unwrap();
    println!("icons written to {}", dir.display());
}

/// Straight-alpha RGBA pixels of the icon at `size` px.
fn render(size: u32, kind: Kind) -> Vec<u8> {
    let ss = if size <= 64 { 8 } else if size <= 256 { 4 } else { 2 };
    let n = (size * ss) as usize;
    let ctx = egui::Context::default();
    style::install(&ctx);
    let mut input = egui::RawInput::default();
    input.screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(size as f32, size as f32)));
    input.max_texture_side = Some(8192);
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(ss as f32);
    let mut textures: HashMap<egui::TextureId, Tex> = HashMap::new();
    let mut shapes = vec![];
    // a few passes, so that the fonts are loaded and the glyph atlas is complete
    for _ in 0..3 {
        let out = ctx.run_pass(input.clone(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            match kind {
                Kind::Free => paint_free(&painter, size as f32),
                Kind::Tile => paint_tile(&painter, size as f32),
            }
        });
        for (id, deltas) in &out.textures_delta.set {
            for d in deltas.iter() {
                apply_delta(&mut textures, *id, d);
            }
        }
        shapes = out.shapes;
    }
    let ppp = ctx.pixels_per_point();
    let mut buf = vec![[0f32; 4]; n * n];
    for cp in ctx.tessellate(shapes, ppp) {
        let Primitive::Mesh(mesh) = cp.primitive else { continue };
        let tex = &textures[&mesh.texture_id];
        let c = cp.clip_rect;
        let clip = ((c.min.x * ppp).max(0.0), (c.min.y * ppp).max(0.0), (c.max.x * ppp).min(n as f32), (c.max.y * ppp).min(n as f32));
        for t in mesh.indices.chunks(3) {
            let v = [mesh.vertices[t[0] as usize], mesh.vertices[t[1] as usize], mesh.vertices[t[2] as usize]];
            fill_triangle(&mut buf, n, &v, ppp, tex, clip);
        }
    }
    downsample(&buf, n, ss as usize)
}

/// Free-standing logo with a small margin. The lens gets a white backing: the icon must read
/// the same on light and dark backgrounds (in the app, the lens lets the background through).
fn paint_free(painter: &egui::Painter, size: f32) {
    let m = size * 0.04;
    let rect = Rect::from_min_size(pos2(m, m), vec2(size - 2.0 * m, size - 2.0 * m));
    let k = rect.width() / 100.0;
    painter.circle_filled(rect.min + vec2(40.0, 40.0) * k, 34.0 * k, Color32::WHITE);
    style::paint_logo(painter, rect);
}

/// macOS app icon: the logo on a rounded square, on Apple's 1024 grid (824 square, 100 margins).
fn paint_tile(painter: &egui::Painter, size: f32) {
    let s = size / 1024.0;
    let tile = Rect::from_min_size(pos2(100.0 * s, 100.0 * s), vec2(824.0 * s, 824.0 * s));
    let r = 185.0 * s;
    let cr = CornerRadius::same(r.round().clamp(0.0, 255.0) as u8);
    let shadow = egui::epaint::Shadow { offset: [0, (12.0 * s).round() as i8], blur: (30.0 * s).round() as u8, spread: 0, color: Color32::from_black_alpha(70) };
    painter.add(shadow.as_shape(tile, cr));
    let body: [(f32, Color32, f32, Color32); 1] = [(0.0, Color32::WHITE, 1.0, Color32::from_rgb(0xD5, 0xE0, 0xEE))];
    painter.add(aqua::gradient_mesh(tile, r, &body));
    painter.rect_stroke(tile, cr, Stroke::new((2.0 * s).max(0.5), Color32::from_black_alpha(38)), StrokeKind::Inside);
    let w = 690.0 * s;
    style::paint_logo(painter, Rect::from_center_size(tile.center() + vec2(8.0 * s, 4.0 * s), vec2(w, w)));
}

/// Texture in premultiplied RGBA, 0..1 (gamma space, as egui stores it).
struct Tex {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

fn apply_delta(textures: &mut HashMap<egui::TextureId, Tex>, id: egui::TextureId, d: &egui::epaint::ImageDelta) {
    let egui::ImageData::Color(img) = &d.image;
    let [w, h] = img.resolution();
    let px: Vec<[f32; 4]> = img.pixels().iter().map(|c| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, c.a() as f32 / 255.0]).collect();
    match d.pos {
        None => {
            textures.insert(id, Tex { w, h, px });
        }
        Some([x0, y0]) => {
            let t = textures.get_mut(&id).unwrap();
            for y in 0..h {
                t.px[(y0 + y) * t.w + x0..(y0 + y) * t.w + x0 + w].copy_from_slice(&px[y * w..(y + 1) * w]);
            }
        }
    }
}

/// Bilinear sample, clamped to the edges.
fn sample(t: &Tex, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (u * t.w as f32 - 0.5, v * t.h as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |xi: f32, yi: f32| t.px[(yi as i64).clamp(0, t.h as i64 - 1) as usize * t.w + (xi as i64).clamp(0, t.w as i64 - 1) as usize];
    let (a, b, c, d) = (at(x0, y0), at(x0 + 1.0, y0), at(x0, y0 + 1.0), at(x0 + 1.0, y0 + 1.0));
    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
}

/// Fills one triangle: vertex colour × texture, blended "over" with premultiplied alpha in gamma
/// space, like egui's own renderers.
fn fill_triangle(buf: &mut [[f32; 4]], n: usize, v: &[egui::epaint::Vertex; 3], ppp: f32, tex: &Tex, clip: (f32, f32, f32, f32)) {
    let p: [(f32, f32); 3] = std::array::from_fn(|i| (v[i].pos.x * ppp, v[i].pos.y * ppp));
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area.abs() < 1e-12 {
        return;
    }
    let lo = |f: fn(&(f32, f32)) -> f32, c: f32| p.iter().map(f).fold(f32::MAX, f32::min).max(c).floor().max(0.0) as usize;
    let hi = |f: fn(&(f32, f32)) -> f32, c: f32| p.iter().map(f).fold(f32::MIN, f32::max).min(c).ceil().min(n as f32).max(0.0) as usize;
    let (x0, x1, y0, y1) = (lo(|q| q.0, clip.0), hi(|q| q.0, clip.2), lo(|q| q.1, clip.1), hi(|q| q.1, clip.3));
    let col: [[f32; 4]; 3] = std::array::from_fn(|i| {
        let c = v[i].color;
        [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, c.a() as f32 / 255.0]
    });
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((p[1].0 - px) * (p[2].1 - py) - (p[2].0 - px) * (p[1].1 - py)) / area;
            let w1 = ((p[2].0 - px) * (p[0].1 - py) - (p[0].0 - px) * (p[2].1 - py)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                continue;
            }
            let uv = |k: usize| w0 * [v[0].uv.x, v[0].uv.y][k] + w1 * [v[1].uv.x, v[1].uv.y][k] + w2 * [v[2].uv.x, v[2].uv.y][k];
            let t = sample(tex, uv(0), uv(1));
            let src: [f32; 4] = std::array::from_fn(|k| (w0 * col[0][k] + w1 * col[1][k] + w2 * col[2][k]) * t[k]);
            let d = &mut buf[y * n + x];
            for k in 0..4 {
                d[k] = src[k] + d[k] * (1.0 - src[3]);
            }
        }
    }
}

/// Box filter `ss`×`ss` → straight-alpha RGBA bytes.
fn downsample(big: &[[f32; 4]], n: usize, ss: usize) -> Vec<u8> {
    let m = n / ss;
    let mut out = vec![0u8; m * m * 4];
    for y in 0..m {
        for x in 0..m {
            let mut acc = [0f32; 4];
            for dy in 0..ss {
                for dx in 0..ss {
                    let p = big[(y * ss + dy) * n + x * ss + dx];
                    for k in 0..4 {
                        acc[k] += p[k];
                    }
                }
            }
            let a = acc[3] / (ss * ss) as f32;
            let o = &mut out[(y * m + x) * 4..(y * m + x) * 4 + 4];
            for k in 0..3 {
                o[k] = if a > 0.0 { (acc[k] / (ss * ss) as f32 / a).clamp(0.0, 1.0).mul_add(255.0, 0.5) as u8 } else { 0 };
            }
            o[3] = a.clamp(0.0, 1.0).mul_add(255.0, 0.5) as u8;
        }
    }
    out
}

fn png_bytes(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, size, size);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

/// .ico: 32-bit bitmaps below 256 px (read everywhere), PNG at 256 px.
fn ico_bytes(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let (mut dir, mut data) = (vec![], vec![]);
    let first = 6 + 16 * images.len();
    for (s, rgba) in images {
        let blob = if *s >= 256 { png_bytes(*s, rgba) } else { dib_bytes(*s, rgba) };
        let side = if *s >= 256 { 0 } else { *s as u8 };
        dir.extend([side, side, 0, 0]);
        dir.extend(1u16.to_le_bytes());
        dir.extend(32u16.to_le_bytes());
        dir.extend((blob.len() as u32).to_le_bytes());
        dir.extend(((first + data.len()) as u32).to_le_bytes());
        data.extend(blob);
    }
    let mut out = vec![0, 0, 1, 0];
    out.extend((images.len() as u16).to_le_bytes());
    out.extend(dir);
    out.extend(data);
    out
}

/// Icon bitmap: BITMAPINFOHEADER, BGRA rows bottom-up, then the 1-bit mask (set = transparent).
fn dib_bytes(s: u32, rgba: &[u8]) -> Vec<u8> {
    let mask_row = s.div_ceil(32) as usize * 4;
    let mut b = vec![];
    b.extend(40u32.to_le_bytes());
    b.extend((s as i32).to_le_bytes());
    b.extend((2 * s as i32).to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend((s * s * 4 + (mask_row as u32) * s).to_le_bytes());
    b.extend([0u8; 16]);
    for y in (0..s).rev() {
        for x in 0..s {
            let i = ((y * s + x) * 4) as usize;
            b.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    for y in (0..s).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..s {
            if rgba[((y * s + x) * 4 + 3) as usize] == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        b.extend(row);
    }
    b
}

/// .icns: "icns" header, then one (type, length, PNG data) block per size.
fn icns_bytes(entries: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = vec![];
    for (t, png) in entries {
        body.extend(t);
        body.extend(((png.len() + 8) as u32).to_be_bytes());
        body.extend(png);
    }
    let mut out = b"icns".to_vec();
    out.extend(((body.len() + 8) as u32).to_be_bytes());
    out.extend(body);
    out
}
