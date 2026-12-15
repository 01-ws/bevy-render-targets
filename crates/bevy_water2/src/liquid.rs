//! Liquids: what a sheet is made of, as data.
//!
//! A [`Water`] is water by default, and every one of its looks is a setting.
//! A [`Liquid`] is a set of those settings that makes a kind of liquid: an
//! ocean, an emerald lake, a pool so clear it is diamond blue, a swamp,
//! poison, lava. Start from one and change what you like:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water2::{Liquid, Water};
//!
//! fn pour(mut commands: Commands) {
//!     commands.spawn((
//!         Water {
//!             size: Vec2::new(12.0, 8.0),
//!             // Hotter than the preset: more of it glows, and yellower.
//!             temperature: 1500.0,
//!             ..Liquid::Lava.water()
//!         },
//!         Transform::from_xyz(0.0, 0.2, 0.0),
//!     ));
//! }
//! ```
//!
//! What a liquid is, by what it does to light and how it moves:
//!
//! - **Its body.** [`Water::color`] is what its depth looks like and
//!   [`Water::clarity`] how far one sees into it: an emerald lake is clear
//!   water tinted green, diamond blue is clearer still and blue-cyan, a
//!   swamp is murky brown-green, lava is opaque.
//! - **Its surface.** [`Water::roughness`] (glassy to matt between the
//!   ripples) and [`Water::ior`] (how much it bends what is under it and
//!   how much it reflects head on: 1.33 is water's 2%).
//! - **How thick it is.** [`Water::viscosity`]: in a thick liquid the short
//!   waves die, the swell runs slower and heavier, rings spread less and
//!   bubbles rise slowly.
//! - **Its foam**, in [`Water::foam_color`]: poison froths green.
//! - **Its light.** A liquid that is hot enough glows: [`Water::glow`] says
//!   how brightly (in nits, as an emissive surface's light is), in the
//!   colour of a body at [`Water::temperature`] (the cracks between plates
//!   hottest and yellow, their edges a dull red), or in
//!   [`Water::glow_color`].
//! - **A crust** ([`Water::crust`]): plates that float on it and drift with
//!   its flow, with the liquid showing (and glowing) in the cracks between
//!   them; the waves pull the cracks open. Cooled rock on lava, scum or
//!   algae on a swamp: the same layer with other settings.
//! - **What it does on its own**: [`Water::bubbles`] that rise, swell and
//!   burst (through the crust, where there is one), and [`Water::shimmer`],
//!   hot air wavering what is seen of the surface.
//!
//! Embers, steam and smoke over a liquid are particles, which this crate
//! does not draw: a pack places an effect beside the water for them.

use bevy::prelude::*;

use crate::{Form, Water};

/// A kind of liquid: a preset of [`Water`]'s looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Liquid {
    /// Water as [`Water::default`] has it: a little green, a little murky.
    #[default]
    Water,
    /// Open sea: deep blue, clearer, rougher, whiter foam.
    Ocean,
    /// A clear lake tinted green, as over pale stone and weed.
    Emerald,
    /// Very clear water with a blue-cyan tint, as in a limestone pool.
    Diamond,
    /// Murky brown-green, a little thick, with scum floating on it and
    /// marsh gas bubbling up.
    Swamp,
    /// Toxic green and cloudy, syrupy, faintly glowing, bubbling, with
    /// green froth.
    Poison,
    /// Molten rock in layers: a glowing melt, plates of dark cooled crust on
    /// it with glowing cracks between them, and lumpy grey islands of slag
    /// over that; slow heavy waves, blisters that burst.
    Lava,
    /// Bubbling black tar: near black, very glossy, very thick, slow large
    /// bubbles, a thick rim at its edges.
    Tar,
    /// Black-brown oil with a rainbow film on it, runnier than tar.
    Oil,
    /// A pool of blood: dark red, nearly opaque, thick, wet, darker and
    /// congealed towards its edges.
    Blood,
    /// Brown mud, opaque, thick, a few slow bubbles.
    Mud,
    /// Bright yellow-green acid, faintly glowing, fizzing.
    Acid,
    /// Molten metal: bright, hot, reflective, with slag on it.
    MoltenMetal,
    /// Milky turquoise meltwater, full of rock flour.
    Glacial,
    /// A hot spring: clear blue, pale in its shallows, a mineral crust
    /// round its rim, a little gas and shimmer.
    HotSpring,
    /// Mercury: a liquid mirror.
    Mercury,
}

impl Liquid {
    /// Every liquid, in order.
    pub const ALL: [Liquid; 16] = [
        Liquid::Water,
        Liquid::Ocean,
        Liquid::Emerald,
        Liquid::Diamond,
        Liquid::Swamp,
        Liquid::Poison,
        Liquid::Lava,
        Liquid::Tar,
        Liquid::Oil,
        Liquid::Blood,
        Liquid::Mud,
        Liquid::Acid,
        Liquid::MoltenMetal,
        Liquid::Glacial,
        Liquid::HotSpring,
        Liquid::Mercury,
    ];

    /// Its name, as a pack's manifest says it (`liquid = "lava"`).
    pub fn name(self) -> &'static str {
        match self {
            Liquid::Water => "water",
            Liquid::Ocean => "ocean",
            Liquid::Emerald => "emerald",
            Liquid::Diamond => "diamond",
            Liquid::Swamp => "swamp",
            Liquid::Poison => "poison",
            Liquid::Lava => "lava",
            Liquid::Tar => "tar",
            Liquid::Oil => "oil",
            Liquid::Blood => "blood",
            Liquid::Mud => "mud",
            Liquid::Acid => "acid",
            Liquid::MoltenMetal => "molten_metal",
            Liquid::Glacial => "glacial",
            Liquid::HotSpring => "hot_spring",
            Liquid::Mercury => "mercury",
        }
    }

    /// The liquid of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|liquid| liquid.name() == name)
    }

    /// A sheet of it, with [`Water`]'s defaults for everything that is not
    /// its look (size, flow, swell, shore...).
    pub fn water(self) -> Water {
        let mut water = Water::default();
        self.pour(&mut water);
        water
    }

    /// Makes `water` this liquid: every look it has is set, and what is
    /// not a look (its size, flow, swell, shore, rain) stays.
    pub fn pour(self, water: &mut Water) {
        let look = self.look();
        water.color = look.color;
        water.clarity = look.clarity;
        water.waves = look.waves;
        water.wave_length = look.wave_length;
        water.foam = look.foam;
        water.reflect = look.reflect;
        water.reflection = look.reflection;
        water.edge_foam = look.edge_foam;
        water.chop = look.chop;
        water.pace = look.pace;
        water.roughness = look.roughness;
        water.ior = look.ior;
        water.viscosity = look.viscosity;
        water.foam_color = look.foam_color;
        water.glow = look.glow;
        water.glow_color = look.glow_color;
        water.temperature = look.temperature;
        water.crust = look.crust;
        water.crust_size = look.crust_size;
        water.crust_color = look.crust_color;
        water.bubbles = look.bubbles;
        water.bubble_size = look.bubble_size;
        water.shimmer = look.shimmer;
        water.shallow_color = look.shallow_color;
        water.silt = look.silt;
        water.sheen = look.sheen;
        water.metallic = look.metallic;
        water.rim = look.rim;
        water.rim_color = look.rim_color;
        water.slag = look.slag;
        water.slag_size = look.slag_size;
        water.slag_color = look.slag_color;
        water.form = look.form;
        water.relief = look.relief;
        water.relief_size = look.relief_size;
        water.relief_speed = look.relief_speed;
        water.trail = look.trail;
    }

    /// Its looks, on a default sheet.
    fn look(self) -> Water {
        let water = Water::default();
        match self {
            Liquid::Water => water,
            Liquid::Ocean => Water {
                color: Color::srgb(0.06, 0.24, 0.36),
                clarity: 3.0,
                waves: 0.5,
                wave_length: 2.6,
                foam: 0.6,
                chop: 0.8,
                ..water
            },
            Liquid::Emerald => Water {
                color: Color::srgb(0.02, 0.5, 0.3),
                clarity: 3.0,
                waves: 0.3,
                ..water
            },
            Liquid::Diamond => Water {
                color: Color::srgb(0.0, 0.55, 0.85),
                clarity: 5.0,
                waves: 0.25,
                roughness: 0.03,
                ..water
            },
            Liquid::Swamp => Water {
                color: Color::srgb(0.2, 0.22, 0.09),
                clarity: 0.25,
                waves: 0.12,
                wave_length: 1.2,
                foam: 0.3,
                reflection: 0.7,
                edge_foam: 0.4,
                pace: 0.8,
                roughness: 0.12,
                viscosity: 0.15,
                foam_color: Color::srgb(0.75, 0.72, 0.55),
                crust: 0.4,
                crust_size: 0.6,
                crust_color: Color::srgb(0.16, 0.22, 0.05),
                bubbles: 0.12,
                bubble_size: 0.08,
                ..water
            },
            Liquid::Poison => Water {
                color: Color::srgb(0.2, 0.6, 0.04),
                clarity: 0.3,
                waves: 0.15,
                wave_length: 1.4,
                foam: 0.5,
                reflection: 0.6,
                edge_foam: 1.0,
                chop: 0.4,
                pace: 0.6,
                roughness: 0.08,
                ior: 1.4,
                viscosity: 0.4,
                foam_color: Color::srgb(0.55, 1.0, 0.2),
                glow: 4000.0,
                glow_color: Color::srgb(0.35, 1.0, 0.1),
                bubbles: 0.55,
                bubble_size: 0.22,
                sheen: 0.15,
                ..water
            },
            Liquid::Lava => Water {
                color: Color::srgb(0.24, 0.05, 0.02),
                clarity: 0.02,
                waves: 0.12,
                wave_length: 5.0,
                foam: 0.0,
                reflect: false,
                reflection: 0.0,
                edge_foam: 0.0,
                chop: 0.2,
                pace: 0.35,
                roughness: 0.55,
                ior: 1.6,
                viscosity: 1.0,
                foam_color: Color::srgb(0.1, 0.08, 0.07),
                glow: 30_000.0,
                glow_color: Color::srgb(1.0, 0.35, 0.05),
                temperature: 1450.0,
                crust: 0.72,
                crust_size: 1.3,
                crust_color: Color::srgb(0.07, 0.06, 0.055),
                bubbles: 0.3,
                bubble_size: 0.5,
                shimmer: 0.6,
                slag: 0.3,
                slag_size: 0.9,
                slag_color: Color::srgb(0.17, 0.16, 0.15),
                form: Form::Ropes,
                relief: 0.16,
                relief_size: 1.1,
                relief_speed: 1.0,
                trail: 5.0,
                ..water
            },
            Liquid::Tar => Water {
                color: Color::srgb(0.02, 0.018, 0.016),
                clarity: 0.01,
                waves: 0.06,
                wave_length: 4.0,
                foam: 0.0,
                edge_foam: 0.0,
                chop: 0.1,
                pace: 0.3,
                roughness: 0.02,
                ior: 1.6,
                viscosity: 1.0,
                bubbles: 0.3,
                bubble_size: 1.0,
                foam_color: Color::srgb(0.08, 0.07, 0.06),
                sheen: 0.08,
                rim: 0.3,
                rim_color: Color::srgb(0.11, 0.08, 0.05),
                form: Form::Swells,
                relief: 0.25,
                relief_size: 1.6,
                relief_speed: 1.0,
                trail: 5.5,
                ..water
            },
            Liquid::Oil => Water {
                color: Color::srgb(0.06, 0.035, 0.015),
                clarity: 0.04,
                waves: 0.15,
                wave_length: 2.5,
                foam: 0.0,
                edge_foam: 0.0,
                chop: 0.3,
                pace: 0.6,
                roughness: 0.03,
                ior: 1.47,
                viscosity: 0.45,
                sheen: 1.0,
                form: Form::Folds,
                relief: 0.05,
                relief_size: 1.4,
                relief_speed: 1.0,
                trail: 3.5,
                ..water
            },
            Liquid::Blood => Water {
                color: Color::srgb(0.32, 0.015, 0.02),
                clarity: 0.06,
                waves: 0.1,
                wave_length: 2.0,
                foam: 0.15,
                edge_foam: 0.4,
                chop: 0.3,
                pace: 0.6,
                roughness: 0.1,
                ior: 1.36,
                viscosity: 0.5,
                foam_color: Color::srgb(0.65, 0.18, 0.18),
                rim: 0.45,
                rim_color: Color::srgb(0.09, 0.008, 0.01),
                form: Form::Still,
                relief: 0.012,
                relief_size: 0.7,
                relief_speed: 1.0,
                trail: 4.0,
                ..water
            },
            Liquid::Mud => Water {
                color: Color::srgb(0.3, 0.21, 0.12),
                clarity: 0.03,
                waves: 0.06,
                wave_length: 3.0,
                foam: 0.15,
                reflection: 0.12,
                edge_foam: 0.3,
                chop: 0.2,
                pace: 0.4,
                roughness: 0.3,
                viscosity: 0.75,
                foam_color: Color::srgb(0.55, 0.45, 0.32),
                bubbles: 0.12,
                bubble_size: 0.4,
                silt: 1.0,
                form: Form::Lumps,
                relief: 0.22,
                relief_size: 0.5,
                relief_speed: 1.0,
                trail: 7.0,
                ..water
            },
            Liquid::Acid => Water {
                color: Color::srgb(0.7, 0.9, 0.08),
                clarity: 0.6,
                waves: 0.25,
                foam: 0.5,
                edge_foam: 1.2,
                roughness: 0.05,
                viscosity: 0.1,
                foam_color: Color::srgb(0.92, 1.0, 0.5),
                glow: 3000.0,
                glow_color: Color::srgb(0.8, 1.0, 0.15),
                bubbles: 0.7,
                bubble_size: 0.1,
                sheen: 0.2,
                silt: 0.4,
                ..water
            },
            Liquid::MoltenMetal => Water {
                color: Color::srgb(0.75, 0.45, 0.2),
                clarity: 0.01,
                waves: 0.1,
                wave_length: 3.0,
                foam: 0.0,
                reflection: 0.6,
                edge_foam: 0.0,
                chop: 0.2,
                pace: 0.5,
                roughness: 0.12,
                viscosity: 0.6,
                foam_color: Color::srgb(0.3, 0.22, 0.16),
                glow: 150_000.0,
                temperature: 1900.0,
                bubbles: 0.1,
                bubble_size: 0.4,
                shimmer: 0.8,
                metallic: 0.5,
                slag: 0.35,
                slag_size: 0.8,
                slag_color: Color::srgb(0.2, 0.18, 0.17),
                form: Form::Swells,
                relief: 0.05,
                relief_size: 1.6,
                relief_speed: 1.0,
                trail: 3.0,
                ..water
            },
            Liquid::Glacial => Water {
                color: Color::srgb(0.3, 0.72, 0.75),
                shallow_color: Some(Color::srgb(0.6, 0.88, 0.86)),
                clarity: 1.5,
                waves: 0.3,
                silt: 0.7,
                ..water
            },
            Liquid::HotSpring => Water {
                color: Color::srgb(0.02, 0.45, 0.8),
                shallow_color: Some(Color::srgb(0.45, 0.85, 0.8)),
                clarity: 4.0,
                waves: 0.2,
                edge_foam: 0.3,
                bubbles: 0.15,
                bubble_size: 0.06,
                shimmer: 0.15,
                rim: 0.25,
                rim_color: Color::srgb(0.82, 0.66, 0.45),
                ..water
            },
            Liquid::Mercury => Water {
                color: Color::srgb(0.72, 0.73, 0.75),
                clarity: 0.01,
                waves: 0.08,
                wave_length: 1.2,
                foam: 0.0,
                edge_foam: 0.0,
                chop: 0.3,
                roughness: 0.02,
                ior: 1.6,
                viscosity: 0.2,
                metallic: 1.0,
                ..water
            },
        }
    }
}

/// The colour of a body glowing at `kelvin`, linear, with red 1: Tanner
/// Helland's fit of the blackbody colours, as the fire's flames have it
/// (and as the water's shader does for [`Water::temperature`]). For a light
/// over a pool of lava in the colour of its glow.
pub fn blackbody(kelvin: f32) -> LinearRgba {
    let k = kelvin.max(100.0) / 100.0;
    let green = ((99.4708 * k.ln() - 161.1196) / 255.0).clamp(0.0, 1.0);
    let blue = ((138.5177 * (k - 10.0).max(1.0).ln() - 305.0448) / 255.0).clamp(0.0, 1.0);
    LinearRgba::rgb(1.0, green.powf(2.2), blue.powf(2.2))
}

/// How much a surface reflects head on, out of air, by its index of
/// refraction: 2% for water's 1.33.
pub fn head_on(ior: f32) -> f32 {
    let ior = ior.max(1.0);
    ((ior - 1.0) / (ior + 1.0)).powi(2)
}

/// The light a glowing liquid throws on what is round it: an area light the size of the
/// sheet, just over it, facing up. Bevy lights nothing by a surface's glow alone, so without
/// it a lava lake left the rocks over it dark (and under Solari it is the light's stand-in
/// that lights them, `bevy_render_targets::SolariLightStandIn`).
#[derive(Component, Clone, Copy, Debug)]
pub struct GlowLight;

/// On a sheet that has a [`GlowLight`]: that entity.
#[derive(Component, Clone, Copy, Debug)]
pub struct GlowLightOf(pub Entity);

/// The share of a glowing surface's light that is, on average, its peak: the cracks between
/// the plates glow at their middles and dim to their edges.
const GLOW_AVERAGE: f32 = 0.5;
/// How far a glow's light reaches past the sheet's edge, in metres.
const GLOW_REACH: f32 = 25.0;

/// The light over a glowing sheet: its colour, and its lumens for a sheet `size` across.
pub fn glow_light(water: &Water) -> Option<(Color, f32)> {
    if water.glow <= 0.0 {
        return None;
    }
    let color = if water.temperature > 0.0 {
        Color::from(blackbody(water.temperature))
    } else {
        water.glow_color
    };
    // The light leaves through the part the crust leaves open. Bevy's area light is a
    // Lambertian panel: its radiance is its lumens over pi times its area.
    let open = (1.0 - water.crust).clamp(0.05, 1.0);
    let radiance = water.glow * open * GLOW_AVERAGE;
    let lumens = radiance * std::f32::consts::PI * water.size.x * water.size.y;
    Some((color, lumens))
}

/// Keeps each glowing sheet's light: made when it starts to glow, changed with it, taken
/// away when it stops.
pub fn light_glowing_sheets(
    mut commands: Commands,
    sheets: Query<(Entity, &Water, Option<&GlowLightOf>), Changed<Water>>,
    mut lights: Query<&mut bevy::light::RectLight, With<GlowLight>>,
) {
    for (sheet, water, has) in &sheets {
        match (glow_light(water), has) {
            (Some((color, lumens)), Some(of)) => {
                if let Ok(mut light) = lights.get_mut(of.0) {
                    light.color = color;
                    light.intensity = lumens;
                    light.width = water.size.x;
                    light.height = water.size.y;
                    light.range = GLOW_REACH + water.size.max_element() * 0.5;
                }
            }
            (Some((color, lumens)), None) => {
                let light = commands
                    .spawn((
                        GlowLight,
                        bevy::light::RectLight {
                            color,
                            intensity: lumens,
                            range: GLOW_REACH + water.size.max_element() * 0.5,
                            width: water.size.x,
                            height: water.size.y,
                        },
                        // A rectangle light faces its -Z: turned to face up, a little over
                        // the surface so that what stands in it is lit.
                        Transform::from_xyz(0.0, 0.3, 0.0)
                            .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        ChildOf(sheet),
                        Name::new("Glow light"),
                    ))
                    .id();
                commands.entity(sheet).insert(GlowLightOf(light));
            }
            (None, Some(of)) => {
                commands.entity(of.0).despawn();
                commands.entity(sheet).remove::<GlowLightOf>();
            }
            (None, None) => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_liquid_has_a_name_it_is_found_by() {
        for liquid in Liquid::ALL {
            assert_eq!(Liquid::from_name(liquid.name()), Some(liquid));
        }
        assert_eq!(Liquid::from_name("Lava"), None);
        assert_eq!(Liquid::default(), Liquid::Water);
    }

    #[test]
    fn water_is_the_water_there_was() {
        assert_eq!(Liquid::Water.water(), Water::default());
    }

    #[test]
    fn pouring_a_liquid_keeps_what_is_not_a_look() {
        let mut sea = Water {
            size: Vec2::new(80.0, 40.0),
            flow: Vec2::new(0.3, 0.0),
            swell: 0.6,
            shore: true,
            endless: true,
            rain: 0.4,
            ..default()
        };
        Liquid::Lava.pour(&mut sea);
        assert_eq!(sea.size, Vec2::new(80.0, 40.0));
        assert_eq!(sea.flow, Vec2::new(0.3, 0.0));
        assert_eq!(
            (sea.swell, sea.shore, sea.endless, sea.rain),
            (0.6, true, true, 0.4)
        );
        assert_eq!(sea.temperature, 1450.0);
        Liquid::Water.pour(&mut sea);
        assert_eq!(
            sea,
            Water {
                size: Vec2::new(80.0, 40.0),
                flow: Vec2::new(0.3, 0.0),
                swell: 0.6,
                shore: true,
                endless: true,
                rain: 0.4,
                ..default()
            }
        );
    }

    #[test]
    fn the_liquids_are_what_they_say() {
        let lava = Liquid::Lava.water();
        // Opaque, rough, thick, slow, crusted, glowing as a hot body does,
        // and not drawing the scene a second time for a mirror.
        assert!(lava.clarity < 0.05 && lava.roughness > 0.4);
        assert!(lava.viscosity == 1.0 && lava.pace < 0.5 && lava.chop < 0.5);
        assert!(lava.crust > 0.5 && lava.glow > 0.0 && lava.temperature > 1000.0);
        assert!(!lava.reflect && lava.foam == 0.0);
        assert!(lava.bubbles > 0.0 && lava.shimmer > 0.0);

        let poison = Liquid::Poison.water();
        let green = |color: Color| {
            let color = color.to_linear();
            color.green > color.red * 2.0 && color.green > color.blue * 2.0
        };
        assert!(green(poison.color) && green(poison.foam_color) && green(poison.glow_color));
        assert!(poison.bubbles > 0.3 && poison.viscosity > 0.0 && poison.temperature == 0.0);

        // Emerald and diamond are clear water, tinted: green, and blue-cyan
        // and clearer still.
        let (emerald, diamond) = (Liquid::Emerald.water(), Liquid::Diamond.water());
        assert!(emerald.clarity > Water::default().clarity * 2.0);
        assert!(diamond.clarity > emerald.clarity);
        let emerald_color = emerald.color.to_linear();
        let diamond_color = diamond.color.to_linear();
        assert!(
            emerald_color.green > emerald_color.blue && emerald_color.green > emerald_color.red
        );
        assert!(
            diamond_color.blue > diamond_color.green && diamond_color.green > diamond_color.red
        );
        for clear in [emerald, diamond, Liquid::Ocean.water()] {
            assert!(clear.crust == 0.0 && clear.glow == 0.0 && clear.bubbles == 0.0);
            assert_eq!(clear.ior, 1.33);
        }

        // Scum on a swamp is a crust that does not glow.
        let swamp = Liquid::Swamp.water();
        assert!(swamp.crust > 0.0 && swamp.glow == 0.0 && swamp.clarity < 0.5);

        // Lava in layers: a melt that glows, a crust on it, slag over that.
        assert!(lava.slag > 0.0 && lava.slag < lava.crust);
        // Tar is black, glossy and thick, with big slow bubbles and a rim;
        // oil is runnier and has a rainbow film; blood is dark red and
        // congealed at its edge.
        let (tar, oil, blood) = (
            Liquid::Tar.water(),
            Liquid::Oil.water(),
            Liquid::Blood.water(),
        );
        assert!(
            tar.roughness < 0.05 && tar.viscosity == 1.0 && tar.bubble_size >= 0.8 && tar.rim > 0.0
        );
        assert!(oil.sheen == 1.0 && oil.viscosity < tar.viscosity);
        let red = blood.color.to_linear();
        assert!(red.red > red.green * 5.0 && blood.clarity < 0.1 && blood.rim > 0.0);
        let rim = blood.rim_color.to_linear();
        assert!(rim.red < red.red);
        // Metals reflect; molten metal glows hotter than lava and has slag.
        let metal = Liquid::MoltenMetal.water();
        assert!(metal.metallic > 0.0 && metal.temperature > lava.temperature && metal.slag > 0.0);
        assert_eq!(Liquid::Mercury.water().metallic, 1.0);
        // Milky meltwater has silt in it; a hot spring is pale in its
        // shallows and has a mineral rim.
        assert!(Liquid::Glacial.water().silt > 0.5);
        let spring = Liquid::HotSpring.water();
        assert!(spring.shallow_color.is_some() && spring.rim > 0.0);
        assert!(Liquid::Mud.water().clarity < 0.1 && Liquid::Acid.water().glow > 0.0);

        // The thick ones have a form of their own; the water family keeps
        // its ripples and takes no other path.
        assert_eq!(Liquid::Mud.water().form, Form::Lumps);
        assert_eq!(lava.form, Form::Ropes);
        assert_eq!(oil.form, Form::Folds);
        assert_eq!(tar.form, Form::Swells);
        assert_eq!(blood.form, Form::Still);
        for liquid in [
            Liquid::Mud,
            Liquid::Lava,
            Liquid::Oil,
            Liquid::Tar,
            Liquid::Blood,
        ] {
            assert!(liquid.water().has_relief(), "{liquid:?}");
        }
        for liquid in [
            Liquid::Water,
            Liquid::Ocean,
            Liquid::Emerald,
            Liquid::Diamond,
            Liquid::Glacial,
        ] {
            let water = liquid.water();
            assert!(
                water.form == Form::Ripples && !water.has_relief(),
                "{liquid:?}"
            );
        }
        for form in Form::ALL {
            assert_eq!(Form::from_name(form.name()), Some(form));
        }
    }

    #[test]
    fn a_hotter_body_glows_yellower() {
        let dull = blackbody(1000.0);
        let hot = blackbody(1600.0);
        let white = blackbody(6600.0);
        assert_eq!(dull.red, 1.0);
        assert!(dull.green < hot.green && hot.green < white.green);
        assert!(dull.blue == 0.0 && white.blue > 0.9);
    }

    #[test]
    fn water_reflects_two_percent_head_on() {
        assert!((head_on(1.33) - 0.02).abs() < 1e-3);
        assert!(head_on(1.6) > head_on(1.33));
        assert_eq!(head_on(1.0), 0.0);
        assert_eq!(head_on(0.5), 0.0);
    }
    #[test]
    fn a_glowing_liquid_lights_round_it_and_water_does_not() {
        let lava = Liquid::Lava.water();
        let (_, lumens) = glow_light(&lava).expect("lava glows");
        let area = lava.size.x * lava.size.y;
        // Its light comes through the cracks: less than the whole surface at its peak.
        assert!(lumens > 0.0 && lumens < lava.glow * std::f32::consts::PI * area);
        assert!(glow_light(&Liquid::Water.water()).is_none());
        let turned = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * Vec3::NEG_Z;
        assert!(turned.distance(Vec3::Y) < 1e-5, "the light faces up");
    }
}
