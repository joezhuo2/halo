/*
 * The "searching" orb, ported from thinking-orbs 0.3.2 (https://github.com/Jakubantalik/Libraries.dev, packages/thinking-orbs).
 *
 * MIT License
 *
 * Copyright (c) 2026 Jakub Antalik
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

use eframe::egui::{Color32, Painter, Pos2, vec2};
use std::f64::consts::{PI, TAU};

pub const SIZE: f32 = 64.0;
const SPEED: f64 = 2.015;

#[derive(Clone, Copy, Debug)]
struct Dot {
    x: f64,
    y: f64,
    z: f64,
    r: f64,
    white: f64,
    a: f64,
}

fn frame(t: f64) -> Vec<Dot> {
    let (lat_rings, lon_density) = (11usize, 29.0);
    let (r_base, r_depth, r_boost, ink_far, ink_span, dim_base, scan_mul, r_min) = (0.69, 1.955, 1.0, 0.62, 0.54, 0.45, 4.08, 0.3);
    let spin = 0.5;
    let radius = SIZE as f64 / 2.0 * 0.82;
    let rs = (SIZE as f64 / 300.0).powf(0.6);
    let (sy, cy) = (t * spin).sin_cos();
    let (st, ct) = (0.4 + 0.06 * (t * 0.35).sin()).sin_cos();
    let scan = t * (spin + (1.7 - spin) * scan_mul);
    let mut dots = vec![];
    for li in 0..=lat_rings {
        let (sin_lat, cos_lat) = (-PI / 2.0 + li as f64 / lat_rings as f64 * PI).sin_cos();
        let lon_count = ((cos_lat.abs() * lon_density).round() as usize).max(1);
        for lj in 0..lon_count {
            let lon = lj as f64 / lon_count as f64 * TAU;
            let (x, y, z) = (cos_lat * lon.cos(), sin_lat, cos_lat * lon.sin());
            let (x1, z1) = (x * cy + z * sy, -x * sy + z * cy);
            let (y1, z2) = (y * ct - z1 * st, y * st + z1 * ct);
            let depth = (z2 + 1.0) / 2.0;
            let d = (lon + t * spin - scan).sin().atan2((lon + t * spin - scan).cos());
            let boost = (-(d * d) / 0.18).exp() * z2.max(0.0);
            let a = dim_base + (1.0 - dim_base) * boost.min(1.0);
            let r = ((r_base + r_depth * depth + r_boost * boost) * rs).max(r_min);
            dots.push(Dot { x: x1 * radius, y: -y1 * radius, z: z2, r, white: ink_far - ink_span * depth, a });
        }
    }
    dots.sort_by(|a, b| a.z.total_cmp(&b.z));
    dots
}

pub fn paint(painter: &Painter, center: Pos2, scale: f32, time: f64, dark: bool) {
    for dot in frame(time * SPEED) {
        let white = dot.white.clamp(0.0, 1.0);
        let g = ((if dark { 1.0 - white } else { white }) * 255.0).round() as u8;
        let color = Color32::from_rgba_unmultiplied(g, g, g, (dot.a * 255.0).round() as u8);
        painter.circle_filled(center + vec2(dot.x as f32, dot.y as f32) * scale, dot.r as f32 * scale, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searching_orb_is_a_globe_of_dots_with_a_bright_scan_band() {
        let dots = frame(1.3);
        assert!(dots.len() > 150, "{}", dots.len());
        assert!(dots.windows(2).all(|w| w[0].z <= w[1].z));
        assert!(dots.iter().all(|d| (0.45..=1.0).contains(&d.a) && d.r >= 0.3 && d.x.hypot(d.y) <= 26.3));
        assert!(dots.iter().any(|d| d.a < 0.5));
        assert!((0..100).any(|i| frame(i as f64 * 0.1).iter().any(|d| d.a > 0.9)));
        assert_ne!(frame(0.0)[0].x, frame(0.5)[0].x);
    }
}
