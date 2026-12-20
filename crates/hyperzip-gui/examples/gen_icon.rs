//! Generates crisp 4x-supersampled Fluent-style HyperZip V2.0 application icons:
//! - `assets/hyperzip.png` (512x512 RGBA)
//! - `assets/hyperzip.ico` (multi-resolution Windows ICO: 16, 24, 32, 48, 64, 128, 256 px)

use image::{imageops::FilterType, ImageBuffer, Rgba, RgbaImage};
use std::fs::File;
use std::io::{Cursor, Write};
use std::path::Path;

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sdf_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    let out_dist = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_dist = qx.max(qy).min(0.0);
    out_dist + in_dist - r
}

fn point_in_poly(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersect = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / ((yj - yi) + 1e-6) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let proj_x = ax + t * vx;
    let proj_y = ay + t * vy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

fn sdf_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> f32 {
    let mut min_d = f32::MAX;
    let n = poly.len();
    for i in 0..n {
        let (ax, ay) = poly[i];
        let (bx, by) = poly[(i + 1) % n];
        min_d = min_d.min(dist_to_segment(px, py, ax, ay, bx, by));
    }
    if point_in_poly(px, py, poly) {
        -min_d
    } else {
        min_d
    }
}

fn blend(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return [0.0; 4];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sample_pixel(x: f32, y: f32) -> [f32; 4] {
    let mut col = [0.0f32; 4];

    // 1. Soft drop shadow beneath squircle
    let d_shadow = sdf_rounded_box(x, y - 8.0, 256.0, 256.0, 224.0, 224.0, 102.0);
    let shadow_a = (1.0 - smoothstep(-2.0, 22.0, d_shadow)) * 0.32;
    col = blend(col, [0.02, 0.05, 0.18, shadow_a]);

    // 2. Main Fluent rounded squircle background (deep electric blue -> royal indigo)
    let d_bg = sdf_rounded_box(x, y, 256.0, 256.0, 226.0, 226.0, 104.0);
    let bg_mask = 1.0 - smoothstep(-1.5, 1.5, d_bg);
    if bg_mask > 0.001 {
        let diag = ((x - 30.0) * 0.55 + (y - 30.0) * 0.75) / 560.0;
        let c_top = [0.14, 0.49, 1.00]; // #247DFF
        let c_mid = [0.14, 0.27, 0.90]; // #2445E6
        let c_bot = [0.06, 0.11, 0.44]; // #0F1C70
        let base = if diag < 0.55 {
            lerp3(c_top, c_mid, diag / 0.55)
        } else {
            lerp3(c_mid, c_bot, (diag - 0.55) / 0.45)
        };
        // Subtle radial highlight top-left
        let r_hl = (((x - 135.0).powi(2) + (y - 110.0).powi(2)).sqrt() / 270.0).clamp(0.0, 1.0);
        let hl = (1.0 - r_hl).powi(2) * 0.24;
        let rgb = [
            (base[0] + hl).min(1.0),
            (base[1] + hl * 1.1).min(1.0),
            (base[2] + hl * 0.9).min(1.0),
        ];
        col = blend(col, [rgb[0], rgb[1], rgb[2], bg_mask]);

        // Inner glass rim highlight
        let rim = (1.0 - smoothstep(0.0, 4.5, (d_bg + 5.0).abs())) * 0.28 * bg_mask;
        col = blend(col, [1.0, 1.0, 1.0, rim]);

        // 3. Zipper recessed dark track (left-center)
        let d_track = sdf_rounded_box(x, y, 168.0, 256.0, 24.0, 184.0, 14.0);
        let track_a = (1.0 - smoothstep(-1.5, 1.5, d_track)) * 0.58 * bg_mask;
        col = blend(col, [0.03, 0.06, 0.24, track_a]);

        // 4. Alternating silver-blue zipper teeth
        for i in 0..7 {
            let cy = 104.0 + (i as f32) * 26.0;
            let cx = if i % 2 == 0 { 160.0 } else { 176.0 };
            let d_tooth = sdf_rounded_box(x, y, cx, cy, 11.5, 6.5, 3.2);
            let tooth_a = (1.0 - smoothstep(-1.2, 1.2, d_tooth)) * bg_mask;
            if tooth_a > 0.001 {
                let tc = lerp3([0.92, 0.96, 1.0], [0.58, 0.80, 0.99], (x - 148.0) / 40.0);
                col = blend(col, [tc[0], tc[1], tc[2], tooth_a]);
            }
        }

        // 5. Metallic zipper slider head & pull tab
        let d_slider_sh = sdf_rounded_box(x, y - 5.0, 168.0, 326.0, 36.0, 50.0, 20.0);
        let sh_a = (1.0 - smoothstep(-2.0, 12.0, d_slider_sh)) * 0.35 * bg_mask;
        col = blend(col, [0.01, 0.03, 0.15, sh_a]);

        let d_slider = sdf_rounded_box(x, y, 168.0, 322.0, 35.0, 48.0, 19.0);
        let d_hole = sdf_rounded_box(x, y, 168.0, 336.0, 15.0, 18.0, 8.0);
        let slider_shape = d_slider.max(-d_hole);
        let slider_a = (1.0 - smoothstep(-1.2, 1.2, slider_shape)) * bg_mask;
        if slider_a > 0.001 {
            let sc = lerp3([0.98, 0.99, 1.0], [0.68, 0.84, 0.98], (y - 274.0) / 96.0);
            col = blend(col, [sc[0], sc[1], sc[2], slider_a]);
        }

        // 6. Electric Golden Lightning Bolt (right side — "Hyper" speed)
        let bolt_poly = [
            (346.0, 86.0),
            (220.0, 276.0),
            (304.0, 276.0),
            (262.0, 426.0),
            (412.0, 224.0),
            (322.0, 224.0),
        ];
        let d_bolt_shadow = sdf_polygon(x - 4.0, y - 8.0, &bolt_poly);
        let bolt_sh_a = (1.0 - smoothstep(-2.0, 16.0, d_bolt_shadow)) * 0.38 * bg_mask;
        col = blend(col, [0.02, 0.04, 0.20, bolt_sh_a]);

        let d_bolt = sdf_polygon(x, y, &bolt_poly);
        let bolt_a = (1.0 - smoothstep(-1.5, 1.5, d_bolt)) * bg_mask;
        if bolt_a > 0.001 {
            let bt = ((y - 86.0) / 340.0).clamp(0.0, 1.0);
            let bc = if bt < 0.45 {
                lerp3([1.0, 0.97, 0.65], [1.0, 0.80, 0.16], bt / 0.45)
            } else {
                lerp3([1.0, 0.80, 0.16], [1.0, 0.54, 0.02], (bt - 0.45) / 0.55)
            };
            col = blend(col, [bc[0], bc[1], bc[2], bolt_a]);
        }
    }

    col
}

fn render_master_512() -> RgbaImage {
    let size = 512u32;
    let mut img: RgbaImage = ImageBuffer::new(size, size);
    // 2x2 supersampling per pixel for silky-smooth anti-aliased edges
    let offsets = [0.25f32, 0.75f32];
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for &oy in &offsets {
                for &ox in &offsets {
                    let s = sample_pixel(px as f32 + ox, py as f32 + oy);
                    acc[0] += s[0] * s[3];
                    acc[1] += s[1] * s[3];
                    acc[2] += s[2] * s[3];
                    acc[3] += s[3];
                }
            }
            let a = (acc[3] / 4.0).clamp(0.0, 1.0);
            let (r, g, b) = if acc[3] > 1e-5 {
                (
                    (acc[0] / acc[3]).clamp(0.0, 1.0),
                    (acc[1] / acc[3]).clamp(0.0, 1.0),
                    (acc[2] / acc[3]).clamp(0.0, 1.0),
                )
            } else {
                (0.0, 0.0, 0.0)
            };
            img.put_pixel(
                px,
                py,
                Rgba([
                    (r * 255.0).round() as u8,
                    (g * 255.0).round() as u8,
                    (b * 255.0).round() as u8,
                    (a * 255.0).round() as u8,
                ]),
            );
        }
    }
    img
}

/// Write a standard Windows multi-resolution `.ico` file embedding crisp PNG frames.
fn write_multi_res_ico(master: &RgbaImage, ico_path: &Path) -> std::io::Result<()> {
    let sizes: &[u32] = &[16, 24, 32, 48, 64, 128, 256];
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &sz in sizes {
        let resized = image::imageops::resize(master, sz, sz, FilterType::Lanczos3);
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(resized)
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        frames.push((sz, png_bytes));
    }

    let count = frames.len() as u16;
    let mut out = File::create(ico_path)?;

    // ICONDIR header (6 bytes)
    out.write_all(&0u16.to_le_bytes())?; // reserved
    out.write_all(&1u16.to_le_bytes())?; // type = 1 (ICO)
    out.write_all(&count.to_le_bytes())?; // count

    // ICONDIRENTRY table (16 bytes each)
    let mut offset: u32 = 6 + (count as u32) * 16;
    for (sz, data) in &frames {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.write_all(&[dim, dim, 0, 0])?; // width, height, colorCount, reserved
        out.write_all(&1u16.to_le_bytes())?; // planes
        out.write_all(&32u16.to_le_bytes())?; // bitCount (32-bit RGBA)
        out.write_all(&(data.len() as u32).to_le_bytes())?; // bytesInRes
        out.write_all(&offset.to_le_bytes())?; // imageOffset
        offset += data.len() as u32;
    }

    // Embedded PNG frame payloads
    for (_, data) in &frames {
        out.write_all(data)?;
    }

    out.flush()?;
    Ok(())
}

fn main() {
    let assets_dir = Path::new("assets");
    std::fs::create_dir_all(assets_dir).expect("create assets dir");

    let master = render_master_512();
    let png_path = assets_dir.join("hyperzip.png");
    master.save(&png_path).expect("save hyperzip.png");

    let ico_path = assets_dir.join("hyperzip.ico");
    write_multi_res_ico(&master, &ico_path).expect("write hyperzip.ico");

    println!(
        "Generated {} and {} successfully!",
        png_path.display(),
        ico_path.display()
    );
}
