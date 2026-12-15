//! A fire simulated once, as an app starts, and kept as a looping flipbook.
//!
//! Realistic fire in games is almost always a flipbook made from a fluid
//! simulation, played on a few cards (Houdini, FumeFX or EmberGen bakes; see
//! the NVIDIA "Vulcan" demo, GPU Gems ch. 6). There is nothing to ship
//! here: [`bake`] runs a small 2D smoke-and-fire simulation on the CPU
//! (Stam's stable fluids, with the combustion model of Nguyen et al. 2002)
//! and [`Flipbook::atlas`] packs its frames into one texture, with the
//! motion of each frame, so frames can be blended along it (Guerrilla's
//! motion-vector frame blending).
//!
//! The simulation: fuel is fed in along the bottom in lobes that move about,
//! so the fire has several tongues; where it is hot enough the fuel burns,
//! heating the gas and leaving soot; heat rises (buoyancy) and is lost as
//! the fourth power of temperature, so the tips cool fast and tear off;
//! vorticity confinement keeps the small swirls that numerical damping
//! would smooth away; the velocity is kept free of divergence (a pressure
//! solve). The domain is closed below and open above and at the sides.

/// The simulation grid, in cells: narrower than tall, as a flame is.
pub const WIDTH: usize = 96;
pub const HEIGHT: usize = 192;
/// Frames in the loop, and the atlas they are laid out in.
pub const FRAMES: usize = 64;
pub const GRID: usize = 8;
/// Simulation steps a recorded frame apart.
const STEPS_PER_FRAME: usize = 3;
/// Steps before recording starts: the fire has to be burning.
const WARM_UP: usize = 150;
/// Frames recorded past the loop, faded into its first ones so it loops.
const OVERLAP: usize = 16;
/// The time of one step, seconds.
const DT: f32 = 1.0 / 90.0;

/// One recorded frame: each cell's temperature (0 to about 1), soot, and
/// motion over one frame in the frame's own texture coordinates.
#[derive(Clone)]
pub struct Frame {
    pub heat: Vec<f32>,
    pub soot: Vec<f32>,
    pub motion: Vec<[f32; 2]>,
}

/// The loop: [`FRAMES`] frames, and how much light each gives in all.
pub struct Flipbook {
    pub frames: Vec<Frame>,
    pub emission: Vec<f32>,
}

struct Grid {
    u: Vec<f32>,
    v: Vec<f32>,
    heat: Vec<f32>,
    fuel: Vec<f32>,
    soot: Vec<f32>,
}

#[inline]
fn at(x: usize, y: usize) -> usize {
    y * WIDTH + x
}

fn hash(n: u32) -> f32 {
    let mut h = n.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65535.0
}

/// Smooth 1D noise in 0..1.
fn noise1(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let s = f * f * (3.0 - 2.0 * f);
    let a = hash((i as i32 as u32).wrapping_add(seed.wrapping_mul(7919)));
    let b = hash(((i as i32 + 1) as u32).wrapping_add(seed.wrapping_mul(7919)));
    a + (b - a) * s
}

/// Bilinear sample of `field` at a point in cells (cell centres at
/// integers), clamped to the grid.
fn sample(field: &[f32], x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (WIDTH - 1) as f32);
    let y = y.clamp(0.0, (HEIGHT - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(WIDTH - 1);
    let y1 = (y0 + 1).min(HEIGHT - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let top = field[at(x0, y0)] * (1.0 - fx) + field[at(x1, y0)] * fx;
    let bottom = field[at(x0, y1)] * (1.0 - fx) + field[at(x1, y1)] * fx;
    top * (1.0 - fy) + bottom * fy
}

impl Grid {
    fn new() -> Self {
        let n = WIDTH * HEIGHT;
        Self {
            u: vec![0.0; n],
            v: vec![0.0; n],
            heat: vec![0.0; n],
            fuel: vec![0.0; n],
            soot: vec![0.0; n],
        }
    }

    /// Fuel and a spark along the bottom, in lobes that move about.
    fn feed(&mut self, time: f32, seed: u32) {
        let band = (WIDTH as f32 * 0.8) as usize;
        let start = (WIDTH - band) / 2;
        for x in start..start + band {
            let across = (x - start) as f32 / band as f32;
            // Four jets, as the gaps between logs make: each drifts a little
            // and breathes on its own at about 2 Hz, so the tongues part,
            // lean and join.
            let mut feed: f32 = 0.0;
            for jet in 0..4u32 {
                let k = jet as f32;
                let centre = 0.14 + 0.24 * k + 0.05 * (time * (0.6 + 0.23 * k) + k * 1.7).sin();
                let width = 0.1 + 0.04 * noise1(time * 0.8 + k * 3.0, seed + 7);
                let breathe = 0.35 + 0.65 * noise1(time * 2.1 + k * 5.3, seed + 3 + jet);
                let d = (across - centre) / width;
                feed = feed.max((-d * d).exp() * breathe);
            }
            for y in 2..7 {
                let i = at(x, y);
                self.fuel[i] = self.fuel[i].max(feed);
                self.heat[i] = self.heat[i].max(0.35 * feed);
                self.v[i] = self.v[i].max(25.0 * feed);
            }
        }
    }

    /// Fuel burns where it is hot, heating the gas and leaving soot; heat is
    /// lost as its fourth power, so the tips cool fast.
    fn burn(&mut self) {
        for i in 0..self.heat.len() {
            let mut heat = self.heat[i];
            if heat > 0.12 && self.fuel[i] > 0.0 {
                let burnt = (self.fuel[i] * 3.0 * DT).min(self.fuel[i]);
                self.fuel[i] -= burnt;
                heat += 6.0 * burnt;
                self.soot[i] += 0.6 * burnt * (1.0 - heat).max(0.0) + 0.02 * burnt;
            }
            heat -= 26.0 * heat.powi(4) * DT + 0.7 * heat * DT;
            self.heat[i] = heat.clamp(0.0, 1.5);
            self.soot[i] = (self.soot[i] * (1.0 - 0.35 * DT)).min(1.0);
            self.fuel[i] *= 1.0 - 0.5 * DT;
        }
    }

    /// Buoyancy (heat lifts, soot weighs) and vorticity confinement.
    fn forces(&mut self) {
        let mut curl = vec![0.0f32; WIDTH * HEIGHT];
        for y in 1..HEIGHT - 1 {
            for x in 1..WIDTH - 1 {
                curl[at(x, y)] = 0.5
                    * ((self.v[at(x + 1, y)] - self.v[at(x - 1, y)])
                        - (self.u[at(x, y + 1)] - self.u[at(x, y - 1)]));
            }
        }
        let confine = 2.2;
        for y in 2..HEIGHT - 2 {
            for x in 2..WIDTH - 2 {
                let i = at(x, y);
                let gx = 0.5 * (curl[at(x + 1, y)].abs() - curl[at(x - 1, y)].abs());
                let gy = 0.5 * (curl[at(x, y + 1)].abs() - curl[at(x, y - 1)].abs());
                let length = (gx * gx + gy * gy).sqrt() + 1e-5;
                let (nx, ny) = (gx / length, gy / length);
                self.u[i] += confine * ny * curl[i] * DT;
                self.v[i] -= confine * nx * curl[i] * DT;
            }
        }
        for i in 0..self.v.len() {
            // In cells a second squared: about 1.5 m/s² a unit of heat on a
            // domain about a metre high.
            self.v[i] += (1300.0 * self.heat[i] - 300.0 * self.soot[i]) * DT;
            self.u[i] *= 1.0 - 0.6 * DT;
            self.v[i] *= 1.0 - 0.6 * DT;
        }
    }

    /// Takes the divergence out of the velocity: Jacobi iterations on the
    /// pressure, open (zero) at the top and sides, closed below.
    fn project(&mut self) {
        let mut divergence = vec![0.0f32; WIDTH * HEIGHT];
        for y in 1..HEIGHT - 1 {
            for x in 1..WIDTH - 1 {
                divergence[at(x, y)] = 0.5
                    * (self.u[at(x + 1, y)] - self.u[at(x - 1, y)] + self.v[at(x, y + 1)]
                        - self.v[at(x, y - 1)]);
            }
        }
        let mut pressure = vec![0.0f32; WIDTH * HEIGHT];
        let mut next = vec![0.0f32; WIDTH * HEIGHT];
        for _ in 0..40 {
            for y in 1..HEIGHT - 1 {
                for x in 1..WIDTH - 1 {
                    // The bottom row mirrors its neighbour: no flow through it.
                    let below = if y == 1 { pressure[at(x, y)] } else { pressure[at(x, y - 1)] };
                    next[at(x, y)] = (pressure[at(x - 1, y)]
                        + pressure[at(x + 1, y)]
                        + below
                        + pressure[at(x, y + 1)]
                        - divergence[at(x, y)])
                        * 0.25;
                }
            }
            std::mem::swap(&mut pressure, &mut next);
        }
        for y in 1..HEIGHT - 1 {
            for x in 1..WIDTH - 1 {
                let i = at(x, y);
                self.u[i] -= 0.5 * (pressure[at(x + 1, y)] - pressure[at(x - 1, y)]);
                self.v[i] -= 0.5 * (pressure[at(x, y + 1)] - pressure[at(x, y - 1)]);
            }
        }
        for x in 0..WIDTH {
            self.v[at(x, 0)] = 0.0;
        }
    }

    /// Carries every field along the velocity (semi-Lagrangian).
    fn advect(&mut self) {
        let mut out = Grid::new();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let i = at(x, y);
                let px = x as f32 - self.u[i] * DT;
                let py = y as f32 - self.v[i] * DT;
                out.u[i] = sample(&self.u, px, py);
                out.v[i] = sample(&self.v, px, py);
                out.heat[i] = sample(&self.heat, px, py);
                out.fuel[i] = sample(&self.fuel, px, py);
                out.soot[i] = sample(&self.soot, px, py);
            }
        }
        *self = out;
        // What leaves at the edges is gone.
        for y in 0..HEIGHT {
            for x in [0, WIDTH - 1] {
                let i = at(x, y);
                self.heat[i] = 0.0;
                self.soot[i] = 0.0;
                self.fuel[i] = 0.0;
            }
        }
        for x in 0..WIDTH {
            let i = at(x, HEIGHT - 1);
            self.heat[i] = 0.0;
            self.soot[i] = 0.0;
        }
    }

    fn step(&mut self, time: f32, seed: u32) {
        self.feed(time, seed);
        self.burn();
        self.forces();
        self.project();
        self.advect();
    }

    fn record(&self) -> Frame {
        let frame_dt = DT * STEPS_PER_FRAME as f32;
        Frame {
            heat: self.heat.iter().map(|heat| heat.min(1.0)).collect(),
            soot: self.soot.clone(),
            motion: self
                .u
                .iter()
                .zip(&self.v)
                .map(|(u, v)| [u * frame_dt / WIDTH as f32, v * frame_dt / HEIGHT as f32])
                .collect(),
        }
    }
}

/// Runs the simulation and keeps a loop of [`FRAMES`] frames. A second or
/// two of one core.
pub fn bake(seed: u32) -> Flipbook {
    let mut grid = Grid::new();
    let mut time = 0.0;
    for _ in 0..WARM_UP {
        grid.step(time, seed);
        time += DT;
    }
    let mut recorded = Vec::with_capacity(FRAMES + OVERLAP);
    for _ in 0..FRAMES + OVERLAP {
        for _ in 0..STEPS_PER_FRAME {
            grid.step(time, seed);
            time += DT;
        }
        recorded.push(grid.record());
    }
    // The last frames fade into the first, so the loop has no seam.
    let mut frames: Vec<Frame> = recorded[..FRAMES].to_vec();
    for i in 0..OVERLAP {
        let share = i as f32 / OVERLAP as f32;
        let tail = &recorded[FRAMES + i];
        let frame = &mut frames[i];
        for c in 0..frame.heat.len() {
            frame.heat[c] = tail.heat[c] * (1.0 - share) + frame.heat[c] * share;
            frame.soot[c] = tail.soot[c] * (1.0 - share) + frame.soot[c] * share;
            for k in 0..2 {
                frame.motion[c][k] = tail.motion[c][k] * (1.0 - share) + frame.motion[c][k] * share;
            }
        }
    }
    let emission = frames
        .iter()
        .map(|frame| frame.heat.iter().map(|heat| heat.powi(6)).sum::<f32>())
        .collect();
    Flipbook { frames, emission }
}

impl Flipbook {
    /// The frames laid out [`GRID`] by [`GRID`], the first at the top left,
    /// each with its root at the bottom: four 16-bit floats a texel, red the
    /// temperature, green the soot, blue and alpha the motion over one frame
    /// (in the frame's texture coordinates, up positive).
    pub fn atlas(&self) -> (u32, u32, Vec<u8>) {
        let width = WIDTH * GRID;
        let height = HEIGHT * GRID;
        let mut data = vec![0u8; width * height * 8];
        for (index, frame) in self.frames.iter().enumerate() {
            let column = index % GRID;
            let row = index / GRID;
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let c = at(x, y);
                    // The image's rows run down; the simulation's run up.
                    let tx = column * WIDTH + x;
                    let ty = row * HEIGHT + (HEIGHT - 1 - y);
                    let texel = (ty * width + tx) * 8;
                    let values = [frame.heat[c], frame.soot[c], frame.motion[c][0], frame.motion[c][1]];
                    for (k, value) in values.iter().enumerate() {
                        let half = half_bits(*value);
                        data[texel + k * 2..texel + k * 2 + 2].copy_from_slice(&half.to_le_bytes());
                    }
                }
            }
        }
        (width as u32, height as u32, data)
    }
}

/// An f32 as the bits of an IEEE half float (round to nearest, no NaNs).
fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    if exponent <= 0 {
        return sign;
    }
    if exponent >= 31 {
        return sign | 0x7bff;
    }
    let rounded = (mantissa + 0x1000) >> 13;
    if rounded == 0x400 {
        return sign | (((exponent + 1) as u16) << 10);
    }
    sign | ((exponent as u16) << 10) | rounded as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_are_the_floats_they_stand_for() {
        assert_eq!(half_bits(0.0), 0);
        assert_eq!(half_bits(1.0), 0x3c00);
        assert_eq!(half_bits(-2.0), 0xc000);
        assert_eq!(half_bits(0.5), 0x3800);
    }
}
