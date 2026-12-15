//! Bakes the fire simulation and writes a few of its frames side by side as
//! a PPM picture (temperature as a blackbody colour, soot as grey), with the
//! time the bake took: `cargo run -p bevy_render_fire --release --example
//! bake_preview -- out.ppm`.

use bevy_render_fire::sim::{self, HEIGHT, WIDTH};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "fire_preview.ppm".into());
    let started = std::time::Instant::now();
    let book = sim::bake(7);
    eprintln!("baked {} frames in {:.2} s", book.frames.len(), started.elapsed().as_secs_f32());
    let shown = [0, 8, 16, 24, 32, 40, 48, 56];
    let width = WIDTH * shown.len();
    let mut pixels = vec![0u8; width * HEIGHT * 3];
    for (slot, &index) in shown.iter().enumerate() {
        let frame = &book.frames[index];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let c = y * WIDTH + x;
                let t = frame.heat[c].clamp(0.0, 1.0);
                let s = frame.soot[c].clamp(0.0, 1.0);
                // As the renderer weighs it: brightness as the sixth power.
                let glow = (t.powi(6) * 12.0).min(1.0);
                let smoke = s * 0.3;
                let rgb = [
                    (glow + smoke * 0.5).min(1.0),
                    (glow * (0.35 + 0.6 * t) + smoke * 0.5).min(1.0),
                    (glow * t.powi(3) * 0.6 + smoke * 0.5).min(1.0),
                ];
                let p = ((HEIGHT - 1 - y) * width + slot * WIDTH + x) * 3;
                for k in 0..3 {
                    pixels[p + k] = (rgb[k] * 255.0) as u8;
                }
            }
        }
    }
    let mut file = format!("P6\n{width} {HEIGHT}\n255\n").into_bytes();
    file.extend_from_slice(&pixels);
    std::fs::write(&out, file).unwrap();
    let max: f32 = book.frames.iter().flat_map(|f| f.heat.iter()).fold(0.0, |a, b| a.max(*b));
    eprintln!("hottest {max:.2}, emission per frame {:.0}..{:.0}", book.emission.iter().cloned().fold(f32::MAX, f32::min), book.emission.iter().cloned().fold(0.0, f32::max));
}
