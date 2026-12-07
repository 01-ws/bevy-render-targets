//! CPU-side generation of CORTAO's two lookup tables.
//!
//! These mirror the reference implementation's `OccluderLookupTableGenerator.py`
//! and `CORTAOBentNormalLookupTable16Rays.h`.
//!
//! Both tables are small (about 18 KiB and 256 KiB for 16 rays) and only depend
//! on the ray count, so generating them on startup keeps the crate free of
//! platform-specific binary assets.

use core::f32::consts::PI;

/// The number of rays CORTAO traces per pixel. The reference implementation and
/// the shaders in this crate are built around 16 rays, which is the recommended
/// quality/performance balance.
pub(crate) const RAY_COUNT: usize = 16;

/// Directional resolution of the occluder lookup table.
pub(crate) const OCCLUDER_DIRECTION_RESOLUTION: u32 = 24;
/// Radius resolution of the occluder lookup table.
pub(crate) const OCCLUDER_RADIUS_RESOLUTION: u32 = 16;

/// Returns the golden-angle spiral ray directions used by both CORTAO and the
/// occluder lookup table generator.
pub(crate) fn ray_directions() -> [bevy::math::Vec3; RAY_COUNT] {
    let golden_angle = PI * (3.0 - 5.0f32.sqrt());
    core::array::from_fn(|i| {
        let angle = i as f32 * golden_angle;
        let radius = ((i as f32 + 0.5) / RAY_COUNT as f32).sqrt();
        let x = angle.cos() * radius;
        let y = angle.sin() * radius;
        let z = (1.0 - x * x - y * y).sqrt();
        bevy::math::Vec3::new(x, y, z)
    })
}

fn decode_sphere_map(x: f32, y: f32) -> (f32, f32, f32) {
    let ex = x * 2.0 - 1.0;
    let ey = y * 2.0 - 1.0;
    let z = (1.0 - ex * ex - ey * ey).max(0.0);
    let mul = 2.0 * z.sqrt();
    (ex * mul, ey * mul, z * 2.0 - 1.0)
}

/// Generates the 3D occluder lookup table as 16-bit ray masks.
///
/// Data is laid out x-fastest, then y, then z, which is what
/// `wgpu::util::TextureDataOrder::LayerMajor` expects for a 3D texture.
pub(crate) fn generate_occluder_lut() -> Vec<u16> {
    let dir_res = OCCLUDER_DIRECTION_RESOLUTION as usize;
    let radius_res = OCCLUDER_RADIUS_RESOLUTION as usize;
    let dirs = ray_directions();

    let mut output = vec![0u16; dir_res * dir_res * radius_res];
    let max_radius = 2.0f32.sqrt();

    for z in 0..radius_res {
        let occluder_radius = max_radius * (z as f32 + 0.5) / radius_res as f32;
        let occluder_cos_angle = 1.0 - occluder_radius * occluder_radius * 0.5;

        // The reference generator guarantees that every ray is covered by at
        // least the direction texel closest to it. Track that texel here.
        let mut closest = [(-1i32, -1i32, -1.0f32); RAY_COUNT];
        let layer_offset = z * dir_res * dir_res;

        for y in 0..dir_res {
            for x in 0..dir_res {
                let (dx, dy, dz) = decode_sphere_map(
                    (x as f32 + 0.5) / dir_res as f32,
                    (y as f32 + 0.5) / dir_res as f32,
                );

                let mut bits = 0u16;
                if dz != -1.0 {
                    for (i, dir) in dirs.iter().enumerate() {
                        let cos_angle = dx * dir.x + dy * dir.y + dz * dir.z;
                        if cos_angle > closest[i].2 {
                            closest[i] = (x as i32, y as i32, cos_angle);
                        }
                        if cos_angle > occluder_cos_angle {
                            bits |= 1u16 << i;
                        }
                    }
                }

                output[layer_offset + y * dir_res + x] = bits;
            }
        }

        for (i, (x, y, _)) in closest.iter().enumerate() {
            let index = layer_offset + (*y as usize) * dir_res + *x as usize;
            output[index] |= 1u16 << i;
        }
    }

    output
}

/// Generates the 16-ray bent-normal lookup table.
///
/// Each entry stores the tangent-space bent normal's X and Y components as two
/// signed 8-bit SNORM values. The shader reconstructs Z as
/// `sqrt(max(0, 1 - x*x - y*y))`.
pub(crate) fn generate_bent_normal_lut() -> Vec<u32> {
    let dirs = ray_directions();
    let mut table = vec![0u32; 1usize << RAY_COUNT];

    for (bits, entry) in table.iter_mut().enumerate() {
        let mut sum = bevy::math::Vec3::ZERO;
        for (i, dir) in dirs.iter().enumerate() {
            if bits & (1usize << i) == 0 {
                sum += *dir;
            }
        }

        let (x, y) = if sum.length_squared() > 1e-12 {
            let normal = sum.normalize();
            (normal.x, normal.y)
        } else {
            // All rays are occluded. The reference table stores (0, 0) here,
            // which decodes to a +Z bent normal in tangent space.
            (0.0, 0.0)
        };

        let xi = (x * 127.0).round().clamp(-127.0, 127.0) as i32;
        let yi = (y * 127.0).round().clamp(-127.0, 127.0) as i32;

        *entry = ((xi as u32) & 0xFF) | (((yi as u32) & 0xFF) << 8);
    }

    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occluder_lut_is_populated() {
        let lut = generate_occluder_lut();
        assert_eq!(
            lut.len(),
            (OCCLUDER_DIRECTION_RESOLUTION
                * OCCLUDER_DIRECTION_RESOLUTION
                * OCCLUDER_RADIUS_RESOLUTION) as usize
        );
        assert!(lut.iter().any(|bits| *bits != 0));
    }

    #[test]
    fn bent_normal_lut_has_expected_size() {
        let lut = generate_bent_normal_lut();
        assert_eq!(lut.len(), 1 << RAY_COUNT);

        // Fully occluded directions have no meaningful bent normal. The
        // reference table stores (0, 0), which the shader reconstructs as +Z.
        assert_eq!(lut[(1 << RAY_COUNT) - 1], 0);

        // Every stored component must be a valid signed 8-bit SNORM value.
        for entry in lut {
            let x = (entry & 0xFF) as u8 as i8;
            let y = ((entry >> 8) & 0xFF) as u8 as i8;
            assert!((-127..=127).contains(&(x as i32)));
            assert!((-127..=127).contains(&(y as i32)));
        }
    }
}
