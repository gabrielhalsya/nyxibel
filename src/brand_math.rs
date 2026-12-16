// Nyxibel brand mark: pure-std geometry + rasterizer, shared by build.rs, the app and the installer.
// Mark = forward-leaning "N" ribbon plus one detached wing. Normalized glyph space, y grows downward.

#[allow(dead_code)]
pub const RIBBON: [(f32, f32); 3] = [(0.20, 0.78), (0.32, 0.22), (0.64, 0.78)];
#[allow(dead_code)]
pub const WING: [(f32, f32); 2] = [(0.715, 0.52), (0.78, 0.22)];
#[allow(dead_code)]
pub const R_TILE: f32 = 0.060;
#[allow(dead_code)]
pub const R_BARE: f32 = 0.074;
#[allow(dead_code)]
pub const TILE_HALF: f32 = 0.435;
#[allow(dead_code)]
pub const TILE_RADIUS: f32 = 0.22;
#[allow(dead_code)]
pub const GLYPH_TILE: (f32, f32) = (0.13, 0.74);
#[allow(dead_code)]
pub const GLYPH_BARE: (f32, f32) = (0.04, 0.92);

/// (tile fill, tile border, ribbon, wing) for a tile icon.
#[allow(dead_code)]
pub fn tile_palette(light: bool) -> ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) {
    if light {
        ((255, 255, 255), (203, 213, 225), (15, 23, 42), (2, 132, 199))
    } else {
        ((20, 22, 26), (54, 59, 68), (248, 250, 252), (56, 189, 248))
    }
}

/// (ribbon, wing) ink for a frameless glyph (tray).
#[allow(dead_code)]
pub fn bare_palette(light: bool) -> ((u8, u8, u8), (u8, u8, u8)) {
    if light {
        ((15, 23, 42), (2, 132, 199))
    } else {
        ((248, 250, 252), (56, 189, 248))
    }
}

#[allow(dead_code)]
pub fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (ax + dx * t, ay + dy * t);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

#[allow(dead_code)]
pub fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Returns `size*size*4` straight-alpha BGRA bytes, top-down.
#[allow(dead_code)]
pub fn sample_nyxibel_icon_rgba(size: u32, light: bool, with_tile: bool) -> Vec<u8> {
    let n: u32 = if size >= 64 { 4 } else { 8 };
    let (ribbon_c, wing_c) = if with_tile {
        let p = tile_palette(light);
        (p.2, p.3)
    } else {
        bare_palette(light)
    };
    let (fill_c, border_c) = {
        let p = tile_palette(light);
        (p.0, p.1)
    };
    let (g0, gs) = if with_tile { GLYPH_TILE } else { GLYPH_BARE };
    let rs = if with_tile { R_TILE } else { R_BARE };
    let bw = 1.2 / size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            let (mut ar, mut ag, mut ab, mut aa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..n {
                for sx in 0..n {
                    let px = (x as f32 + (sx as f32 + 0.5) / n as f32) / size as f32;
                    let py = (y as f32 + (sy as f32 + 0.5) / n as f32) / size as f32;
                    let mut col: Option<(u8, u8, u8)> = None;
                    if with_tile {
                        let d = sd_rounded_box(px, py, 0.5, 0.5, TILE_HALF, TILE_HALF, TILE_RADIUS);
                        if d <= 0.0 {
                            col = Some(if d > -bw { border_c } else { fill_c });
                        }
                    }
                    let (u, v) = ((px - g0) / gs, (py - g0) / gs);
                    let dp = dist_to_segment(u, v, RIBBON[0].0, RIBBON[0].1, RIBBON[1].0, RIBBON[1].1)
                        .min(dist_to_segment(u, v, RIBBON[1].0, RIBBON[1].1, RIBBON[2].0, RIBBON[2].1))
                        - rs;
                    let dw = dist_to_segment(u, v, WING[0].0, WING[0].1, WING[1].0, WING[1].1) - rs;
                    if dp <= 0.0 {
                        col = Some(ribbon_c);
                    }
                    if dw <= 0.0 {
                        col = Some(wing_c);
                    }
                    if let Some((r, g, b)) = col {
                        ar += r as f32;
                        ag += g as f32;
                        ab += b as f32;
                        aa += 1.0;
                    }
                }
            }
            let total = (n * n) as f32;
            let i = ((y * size + x) * 4) as usize;
            if aa > 0.0 {
                out[i] = (ab / aa).round() as u8;
                out[i + 1] = (ag / aa).round() as u8;
                out[i + 2] = (ar / aa).round() as u8;
                out[i + 3] = (255.0 * aa / total).round() as u8;
            }
        }
    }
    out
}
