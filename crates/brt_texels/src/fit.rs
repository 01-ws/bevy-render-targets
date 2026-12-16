//! What a scene's textures take on the GPU under each texture limit, and the
//! largest limit under which they fit a given room.
//!
//! A texture limit is the largest side a texture is given: the levels of its
//! mip chain above it are left out as it loads (`bevy_textures`). Which limit
//! a scene gets is decided from what is free when it loads and what its own
//! textures need, so a small scene is given its textures as authored on any
//! GPU they fit on, and a large one the largest size that fits. The bytes here
//! are counted as the loader keeps the levels, so the figure is the one the
//! GPU will hold.

/// How a texture's texels are held on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexelLayout {
    /// Four 8-bit channels: a PNG or JPEG as most materials read it.
    Rgba8,
    /// Two: a normal map (`bevy_textures` keeps its X and Y).
    Rg8,
    /// One: an occlusion map on its own.
    R8,
    /// Compressed in 4x4 blocks of 16 bytes (BC7, ASTC 4x4, ETC2 with
    /// alpha): a prepared texture (`brt-pack prepare`), one byte a texel. Its
    /// levels are left out only while the new top level is a whole number of
    /// blocks.
    Blocks4x4,
}

impl TexelLayout {
    fn level_bytes(self, width: u32, height: u32) -> u64 {
        let (w, h) = (width.max(1) as u64, height.max(1) as u64);
        match self {
            Self::Rgba8 => w * h * 4,
            Self::Rg8 => w * h * 2,
            Self::R8 => w * h,
            Self::Blocks4x4 => w.div_ceil(4) * h.div_ceil(4) * 16,
        }
    }
}

/// One texture of a scene: its size as authored and how it is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureFigure {
    pub width: u32,
    pub height: u32,
    pub layout: TexelLayout,
}

impl TextureFigure {
    /// The levels it has: every one down to a texel.
    fn level_count(&self) -> u32 {
        32 - self.width.max(self.height).max(1).leading_zeros()
    }

    /// The side of its top level under `limit` (`None`: as authored).
    pub fn side_at(&self, limit: Option<u32>) -> u32 {
        let (w, h, _) = self.top_at(limit);
        w.max(h)
    }

    /// Its top level under `limit`, and how many levels are left out.
    fn top_at(&self, limit: Option<u32>) -> (u32, u32, u32) {
        let (mut w, mut h) = (self.width.max(1), self.height.max(1));
        let count = self.level_count();
        let mut skip = 0;
        let whole = |w: u32, h: u32| w % 4 == 0 && h % 4 == 0;
        if let Some(limit) = limit {
            while w.max(h) > limit
                && skip + 1 < count
                && (self.layout != TexelLayout::Blocks4x4 || whole((w / 2).max(1), (h / 2).max(1)))
            {
                w = (w / 2).max(1);
                h = (h / 2).max(1);
                skip += 1;
            }
        }
        (w, h, skip)
    }

    /// The bytes it takes on the GPU under `limit`: its kept levels.
    pub fn bytes_at(&self, limit: Option<u32>) -> u64 {
        let (mut w, mut h, skip) = self.top_at(limit);
        let mut bytes = 0;
        for _ in skip..self.level_count() {
            bytes += self.layout.level_bytes(w, h);
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        bytes
    }
}

/// The smallest limit tried: below it a scene's textures are mostly a blur.
pub const SMALLEST_LIMIT: u32 = 256;

/// The bytes of all of `textures` under `limit`.
pub fn bytes_at(textures: &[TextureFigure], limit: Option<u32>) -> u64 {
    textures.iter().map(|texture| texture.bytes_at(limit)).sum()
}

/// The limits that change something for `textures`, largest first: as
/// authored (`None`), then each power of two below the largest side, down to
/// [`SMALLEST_LIMIT`].
pub fn limits_for(textures: &[TextureFigure]) -> Vec<Option<u32>> {
    let largest = textures
        .iter()
        .map(|texture| texture.width.max(texture.height))
        .max()
        .unwrap_or(0);
    let mut limits = vec![None];
    if largest <= SMALLEST_LIMIT {
        return limits;
    }
    // The largest power of two below the largest side.
    let mut side = 1u32 << (31 - (largest - 1).leading_zeros());
    while side >= SMALLEST_LIMIT {
        limits.push(Some(side));
        side /= 2;
    }
    limits
}

/// The texture limit a scene is given in `room` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    /// `None`: as authored.
    pub limit: Option<u32>,
    /// What its textures take under it.
    pub bytes: u64,
    /// Whether they fit; when even [`SMALLEST_LIMIT`] does not, it is that,
    /// and this is false.
    pub fits: bool,
}

/// The largest limit under which `textures` take at most `room` bytes.
pub fn fit(textures: &[TextureFigure], room: u64) -> Fit {
    let limits = limits_for(textures);
    for &limit in &limits {
        let bytes = bytes_at(textures, limit);
        if bytes <= room {
            return Fit {
                limit,
                bytes,
                fits: true,
            };
        }
    }
    let limit = *limits.last().unwrap_or(&None);
    Fit {
        limit,
        bytes: bytes_at(textures, limit),
        fits: false,
    }
}

/// The next limit up from `limit` for `textures` (`None` above it: there is
/// nothing larger), and the next one down (`None` below the smallest).
pub fn neighbours(textures: &[TextureFigure], limit: Option<u32>) -> (Option<Option<u32>>, Option<Option<u32>>) {
    let limits = limits_for(textures);
    let Some(at) = limits.iter().position(|&candidate| candidate == limit) else {
        return (None, None);
    };
    let up = at.checked_sub(1).map(|index| limits[index]);
    let down = limits.get(at + 1).copied();
    (up, down)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn rgba(side: u32) -> TextureFigure {
        TextureFigure {
            width: side,
            height: side,
            layout: TexelLayout::Rgba8,
        }
    }

    #[test]
    fn a_full_chain_is_a_third_more_than_its_top() {
        // 4096²: 64 MiB on top, 4/3 of it with every level, less a little.
        let bytes = rgba(4096).bytes_at(None);
        assert_eq!(bytes, 4 * ((1u64 << 26) - 1) / 3);
        // Under 1024 only the levels from 1024² down are kept.
        assert_eq!(rgba(4096).bytes_at(Some(1024)), rgba(1024).bytes_at(None));
        assert_eq!(rgba(4096).side_at(Some(1024)), 1024);
        // A limit above it changes nothing.
        assert_eq!(rgba(512).bytes_at(Some(2048)), rgba(512).bytes_at(None));
    }

    #[test]
    fn channels_and_blocks_take_their_own_bytes() {
        let normal = TextureFigure {
            layout: TexelLayout::Rg8,
            ..rgba(1024)
        };
        let occlusion = TextureFigure {
            layout: TexelLayout::R8,
            ..rgba(1024)
        };
        let blocks = TextureFigure {
            layout: TexelLayout::Blocks4x4,
            ..rgba(1024)
        };
        assert_eq!(normal.bytes_at(None) * 2, rgba(1024).bytes_at(None));
        assert_eq!(occlusion.bytes_at(None) * 4, rgba(1024).bytes_at(None));
        // A block per 4x4 texels, the levels under 4x4 a whole block each.
        assert_eq!(blocks.layout.level_bytes(1024, 1024), MIB);
        assert_eq!(blocks.layout.level_bytes(2, 2), 16);
    }

    #[test]
    fn a_compressed_texture_keeps_a_top_of_whole_blocks() {
        // 4100's half, 2050, is not a whole number of blocks: it stays as it
        // is, as the loader keeps it.
        let odd = TextureFigure {
            width: 4100,
            height: 4100,
            layout: TexelLayout::Blocks4x4,
        };
        assert_eq!(odd.side_at(Some(1024)), 4100);
        let even = TextureFigure {
            layout: TexelLayout::Blocks4x4,
            ..rgba(4096)
        };
        assert_eq!(even.side_at(Some(1024)), 1024);
    }

    #[test]
    fn the_limits_tried_go_down_from_below_the_largest_side() {
        assert_eq!(
            limits_for(&[rgba(4096), rgba(512)]),
            vec![None, Some(2048), Some(1024), Some(512), Some(256)]
        );
        // A 3000 texture: 2048 is the first limit that changes it.
        assert_eq!(limits_for(&[rgba(3000)])[1], Some(2048));
        assert_eq!(limits_for(&[rgba(256)]), vec![None]);
        assert_eq!(limits_for(&[]), vec![None]);
    }

    #[test]
    fn the_largest_limit_that_fits_is_taken() {
        let scene = vec![rgba(4096); 10];
        let full = bytes_at(&scene, None);
        assert_eq!(
            fit(&scene, full),
            Fit {
                limit: None,
                bytes: full,
                fits: true
            }
        );
        let at_2048 = bytes_at(&scene, Some(2048));
        assert_eq!(fit(&scene, full - 1).limit, Some(2048));
        assert_eq!(fit(&scene, at_2048).limit, Some(2048));
        assert_eq!(fit(&scene, at_2048 - 1).limit, Some(1024));
        // Not even the smallest: the smallest, said not to fit.
        let none = fit(&scene, 0);
        assert_eq!(none.limit, Some(SMALLEST_LIMIT));
        assert!(!none.fits);
    }

    #[test]
    fn the_limits_next_to_one_are_found() {
        let scene = [rgba(4096)];
        assert_eq!(neighbours(&scene, Some(1024)), (Some(Some(2048)), Some(Some(512))));
        assert_eq!(neighbours(&scene, None), (None, Some(Some(2048))));
        assert_eq!(neighbours(&scene, Some(256)), (Some(Some(512)), None));
    }
}
