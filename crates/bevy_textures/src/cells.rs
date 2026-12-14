//! Cells: a texture without its repeat.
//!
//! The surface is laid with hexagonal cells in its texture coordinates.
//! Each cell has its own copy of the material's textures, shifted by a
//! chance that is the cell's own and turned by up to [`Cells::turn`], and a
//! pixel is the copies of the three cells nearest it, each by its share.
//! No two stretches of the surface are then alike.
//!
//! It suits surfaces with no lines to keep: sand, soil, grass, rock, rust,
//! plaster. A texture of bricks or planks has courses that have to meet,
//! and shifting and turning pieces of it breaks them.
//!
//! The method is hex tiling: Heitz and Neyret (2018), in the form Mikkelsen
//! published (2022).

use bevy::prelude::*;

/// A texture laid in cells that each shift and turn their own copy of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cells {
    /// How many cells there are to one repeat of the texture. More cells
    /// are smaller pieces: 1 to 2 keeps a texture's larger shapes whole.
    pub per_repeat: f32,
    /// The most a cell's copy is turned, either way, in radians. Half a
    /// turn is any way round; 0 keeps a texture that has an up.
    pub turn: f32,
    /// How sharply one cell's copy gives way to the next, 1 and over. At 1
    /// two copies fade through each other and blur where they meet; higher
    /// keeps each copy's detail nearer the seam.
    pub contrast: f32,
}

impl Default for Cells {
    fn default() -> Self {
        Self {
            per_repeat: 1.5,
            turn: core::f32::consts::PI,
            contrast: 4.0,
        }
    }
}

impl Cells {
    /// What the shader is given: cells to a repeat, the turn, the contrast.
    pub(crate) fn uniform(cells: Option<Self>) -> Vec4 {
        match cells {
            Some(cells) if cells.per_repeat > 0.0 => {
                Vec4::new(cells.per_repeat, cells.turn, cells.contrast.max(1.0), 0.0)
            }
            _ => Vec4::ZERO,
        }
    }
}

/// The three cells a place is drawn from and the share each has of it, as
/// the shader works them out (`laying.wesl`): for the tests.
#[cfg(test)]
pub(crate) fn cells_at(place: Vec2) -> [(IVec2, f32); 3] {
    let skewed = Vec2::new(place.x - place.y * 0.577_350_27, place.y * 1.154_700_5);
    let low = skewed.floor().as_ivec2();
    let within = skewed - skewed.floor();
    let rest = 1.0 - within.x - within.y;
    let upper = if rest <= 0.0 { 1.0 } else { 0.0 };
    let way = 2.0 * upper - 1.0;
    let flip = upper as i32;
    [
        (low + IVec2::new(flip, flip), -rest * way),
        (low + IVec2::new(flip, 1 - flip), upper - within.y * way),
        (low + IVec2::new(1 - flip, flip), upper - within.x * way),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Places spread over a few repeats, the same on every run.
    fn places() -> impl Iterator<Item = Vec2> {
        (0..2000).map(|index| {
            let index = index as f32;
            Vec2::new((index * 0.7311) % 9.0 - 4.5, (index * 0.3779) % 9.0 - 4.5)
        })
    }

    #[test]
    fn the_three_shares_are_of_one_whole() {
        for place in places() {
            let cells = cells_at(place);
            let sum: f32 = cells.iter().map(|(_, share)| share).sum();
            assert!((sum - 1.0).abs() < 1e-4, "{place}: {sum}");
            assert!(
                cells
                    .iter()
                    .all(|(_, share)| *share >= -1e-5 && *share <= 1.0 + 1e-5)
            );
        }
    }

    #[test]
    fn the_corners_of_a_triangle_have_one_each_of_three_colours() {
        // The shader gives each of its three readings one colour, so a
        // reading changes cell only where its share is nothing.
        let colour = |cell: IVec2| (cell.x - cell.y).rem_euclid(3);
        for place in places() {
            let cells = cells_at(place);
            let mut colours = cells.map(|(cell, _)| colour(cell));
            colours.sort();
            assert_eq!(colours, [0, 1, 2], "{place}: {cells:?}");
        }
    }

    #[test]
    fn a_cell_has_all_of_its_own_middle_and_none_of_the_far_side() {
        // In the skewed grid a cell's middle is a whole point: (2, 1) is at
        // x = 2 + 1 * 0.5, y = 1 * 0.866.
        let middle = Vec2::new(2.5, 0.866_025_4);
        let nearest = cells_at(middle + Vec2::new(0.01, 0.003))
            .into_iter()
            .max_by(|one, other| one.1.total_cmp(&other.1))
            .unwrap();
        assert_eq!(nearest.0, IVec2::new(2, 1));
        assert!(nearest.1 > 0.97);
        // A whole cell away it has no share: it is not one of the three.
        let far = cells_at(middle + Vec2::new(1.3, 0.2));
        assert!(far.iter().all(|(cell, _)| *cell != IVec2::new(2, 1)));
    }

    #[test]
    fn no_cells_is_nothing_for_the_shader_to_lay() {
        assert_eq!(Cells::uniform(None), Vec4::ZERO);
        let none = Cells {
            per_repeat: 0.0,
            ..default()
        };
        assert_eq!(Cells::uniform(Some(none)), Vec4::ZERO);
        let blurred = Cells {
            contrast: 0.2,
            ..default()
        };
        assert_eq!(Cells::uniform(Some(blurred)).z, 1.0);
    }
}
