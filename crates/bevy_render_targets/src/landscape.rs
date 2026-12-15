//! Ground the engine makes, and what grows on it, from a pack's manifest:
//! `[terrain]` (bevy_terrain2), `[[species]]` (bevy_vegetation), `[[rock]]`
//! (bevy_terrain2's boulders) and `[[growth]]` (the scatter crate's growth
//! rules). [`spawn_landscape`] puts the ground in the world with what is to
//! grow on it as its children; once the ground's shape is worked out and
//! every species is grown, [`plant`] places them all as one scatter, a
//! child of the ground too, and marks the ground [`Planted`]. A scene
//! changed is the ground despawned, and everything with it.
//!
//! A sheet of water over the ground with a shore, or one that fills, takes
//! its bed from the ground's heights ([`lay_water`]) and not from its
//! meshes, which are coarse far off.

use bevy::{image::ImageLoaderSettings, prelude::*};
use bevy_render_packs::{GrowthSpec, Pack, RockSpec, SpeciesSpec, TerrainSpec};
use bevy_render_scatter::{
    grow::{grow, Fitness, GrowthRule},
    Kind, Level, Scatter, ScatterParts, ScatterTable,
};
use bevy_terrain2::{
    noise::fractal, rocks, LayerRule, Shaping, Terrain, TerrainLayer, TerrainMap, TerrainShape,
};
use bevy_vegetation::{FoliageMaterial, Form, Grown, Shape, Species, SpeciesTextures, Sway, Tip};
use bevy_water2::{Bed, BedGiven, Fills, Water};

pub use bevy_terrain2::{TerrainDetail, TerrainViewer};
pub use bevy_vegetation::Wind;

pub(crate) struct LandscapePlugin;

impl Plugin for LandscapePlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy_terrain2::TerrainPlugin>() {
            app.add_plugins(bevy_terrain2::TerrainPlugin);
        }
        if !app.is_plugin_added::<bevy_vegetation::VegetationPlugin>() {
            app.add_plugins(bevy_vegetation::VegetationPlugin);
        }
        app.add_plugins(bevy_render_scatter::ScatterMaterialPlugin::<FoliageMaterial>::default())
            .add_systems(
                Update,
                (plant, lay_water)
                    .after(bevy_terrain2::TerrainSystems)
                    .after(bevy_vegetation::VegetationSystems)
                    .before(bevy_water2::WaterSystems),
            );
    }
}

/// On the ground of a pack: what is to grow on it.
#[derive(Component, Clone, Debug)]
pub struct Landscape {
    pub growth: Vec<GrowthSpec>,
    pub seed: u32,
}

/// On a species of a landscape: its id in the manifest.
#[derive(Component, Clone, Debug)]
pub struct SpeciesId(pub String);

/// On a kind of boulder of a landscape: what it is, and its textures.
#[derive(Component, Clone, Debug)]
pub struct Rocks {
    pub spec: RockSpec,
    pub colour: Handle<Image>,
    pub normal: Handle<Image>,
}

/// On a sheet of water over a landscape: its level is this many metres
/// over the ground at its centre ([`lay_water`] puts it there).
#[derive(Component, Clone, Copy, Debug)]
pub struct AboveGround(pub f32);

/// On a landscape once everything that grows on it is placed: how many
/// copies, for a measurement to name.
#[derive(Component, Clone, Copy, Debug)]
pub struct Planted {
    pub copies: usize,
}

fn shape_of(spec: &TerrainSpec) -> TerrainShape {
    use bevy_render_packs::GroundShape;
    let vec2 = |at: [f32; 2]| Vec2::from(at);
    TerrainShape {
        size: Vec2::from(spec.size),
        spacing: spec.spacing,
        seed: spec.seed,
        relief: spec.relief,
        feature: spec.feature,
        roughness: spec.roughness,
        ridges: spec.ridges,
        warp: spec.warp,
        shapes: spec
            .shapes
            .iter()
            .map(|shape| match shape {
                GroundShape::Hill {
                    at,
                    radius,
                    height,
                    mark,
                } => Shaping::Hill {
                    at: vec2(*at),
                    radius: *radius,
                    height: *height,
                    mark: mark.clone(),
                },
                GroundShape::Flat {
                    at,
                    radius,
                    height,
                    edge,
                    mark,
                } => Shaping::Flat {
                    at: vec2(*at),
                    radius: *radius,
                    height: *height,
                    edge: *edge,
                    mark: mark.clone(),
                },
                GroundShape::Stream {
                    course,
                    depth,
                    width,
                    banks,
                    mark,
                    banks_mark,
                } => Shaping::Stream {
                    course: course.iter().copied().map(vec2).collect(),
                    depth: *depth,
                    width: *width,
                    banks: *banks,
                    mark: mark.clone(),
                    banks_mark: banks_mark.clone(),
                },
                GroundShape::Path {
                    course,
                    width,
                    mark,
                } => Shaping::Path {
                    course: course.iter().copied().map(vec2).collect(),
                    width: *width,
                    mark: mark.clone(),
                },
                GroundShape::Rim { width, height } => Shaping::Rim {
                    width: *width,
                    height: *height,
                },
            })
            .collect(),
    }
}

fn species_of(spec: &SpeciesSpec, pack: &Pack, assets: &AssetServer) -> Species {
    let form = match spec.form.as_str() {
        "broadleaf" => Form::Broadleaf,
        "grass" => Form::Grass,
        _ => Form::Conifer,
    };
    Species {
        shape: Shape {
            form,
            height: spec.height,
            crown: spec.crown,
            crown_base: spec.crown_base,
            card: spec.card,
            leafiness: spec.leafiness,
            bark_tile: spec.bark_tile,
        },
        seed: spec.seed,
        variants: spec.variants.max(1),
        bark: spec
            .bark
            .as_ref()
            .map(|bark| SpeciesTextures::load(assets, &pack.asset(bark), false)),
        foliage: SpeciesTextures::load(assets, &pack.asset(&spec.foliage), true),
        tip: if spec.tip == "right" {
            Tip::Right
        } else {
            Tip::Up
        },
        tint: Color::srgb(spec.tint[0], spec.tint[1], spec.tint[2]),
        bark_tint: Color::srgb(spec.bark_tint[0], spec.bark_tint[1], spec.bark_tint[2]),
    }
}

/// The ground of `pack`, if its manifest has a `[terrain]`, with what grows
/// on it as its children. `None` for a pack without one.
pub fn spawn_landscape(
    commands: &mut Commands,
    assets: &AssetServer,
    pack: &Pack,
) -> Option<Entity> {
    let manifest = &pack.manifest;
    let spec = manifest.terrain.as_ref()?;
    let layers = spec
        .layers
        .iter()
        .map(|layer| TerrainLayer {
            tint: Color::srgb(layer.tint[0], layer.tint[1], layer.tint[2]),
            normal_metres: layer.normal_metres,
            ..TerrainLayer::load_with(
                assets,
                &layer.name,
                &pack.asset(&layer.textures),
                &layer.extension,
                layer.metres,
                LayerRule {
                    slope: layer.slope,
                    height: layer.height,
                    marks: layer.marks.clone(),
                    patches: layer.patches,
                    patch_metres: layer.patch_metres,
                    strength: layer.strength,
                },
            )
        })
        .collect();
    // Imported ground (an exported Unreal landscape): heights and weights from
    // images; its grid is centred where `centre` says.
    let imported = spec.heightmap.as_ref().map(|heightmap| {
        let weights: Vec<String> = spec
            .layers
            .iter()
            .filter_map(|layer| layer.weights.as_ref().map(|path| pack.asset(path)))
            .collect();
        bevy_terrain2::ImportedGround::load(
            assets,
            &pack.asset(heightmap),
            spec.height_range,
            Vec2::from(spec.size),
            &weights,
        )
    });
    // How the layers' textures are laid. Imported ground is drawn as it was
    // authored unless the manifest says otherwise: at its own repeat at every
    // distance, as the engine it came from draws it, with no cells or wander
    // the author did not ask for. Ground made here keeps bevy_terrain2's.
    let laying = match (&spec.textured, &imported) {
        (Some(laid), _) => crate::dress::laying(laid),
        (None, Some(_)) => bevy_textures::Textured {
            cells: None,
            scales: None,
            wander: None,
        },
        (None, None) => Terrain::default().laying,
    };
    let ground = commands
        .spawn((
            Terrain {
                shape: shape_of(spec),
                layers,
                chunk_metres: spec.chunk,
                blend: spec.blend,
                imported,
                laying,
                ..default()
            },
            Landscape {
                growth: manifest.growth.clone(),
                seed: spec.seed,
            },
            Transform::from_xyz(spec.centre[0], 0.0, spec.centre[1]),
        ))
        .id();
    for kind in &manifest.species {
        commands.spawn((
            species_of(kind, pack, assets),
            SpeciesId(kind.id.clone()),
            ChildOf(ground),
        ));
    }
    // On the CPU only: `rock_prototypes` makes the copy with mip levels that
    // the GPU gets.
    let cpu_only = |path: String, srgb: bool| {
        assets
            .load_builder()
            .with_settings(move |settings: &mut ImageLoaderSettings| {
                settings.is_srgb = srgb;
                settings.asset_usage = bevy::asset::RenderAssetUsages::MAIN_WORLD;
            })
            .load(path)
    };
    for rock in &manifest.rocks {
        commands.spawn((
            Rocks {
                spec: rock.clone(),
                colour: cpu_only(format!("{}_colour.jpg", pack.asset(&rock.textures)), true),
                normal: cpu_only(format!("{}_normal.jpg", pack.asset(&rock.textures)), false),
            },
            ChildOf(ground),
        ));
    }
    Some(ground)
}

/// What a kind of the scatter is, and how it is drawn.
struct Prototype {
    kind: Kind,
    levels: Vec<Vec<(Handle<Mesh>, Handle<FoliageMaterial>)>>,
}

/// Boulders of a [`Rocks`]: each variant at four levels.
fn rock_prototypes(
    rocks: &Rocks,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<FoliageMaterial>,
) -> Option<Vec<Prototype>> {
    // The copy with its levels is for the GPU alone; the loaded one stays on
    // the CPU only.
    let mipped = |images: &mut Assets<Image>, handle: &Handle<Image>| {
        let mut image = images.get(handle)?.clone();
        bevy_textures::with_mips(&mut image);
        image.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        Some(images.add(image))
    };
    let colour = mipped(images, &rocks.colour)?;
    let normal = mipped(images, &rocks.normal)?;
    let material = materials.add(FoliageMaterial {
        base: StandardMaterial {
            base_color_texture: Some(colour),
            normal_map_texture: Some(normal),
            perceptual_roughness: 0.85,
            ..default()
        },
        extension: Sway::default(),
    });
    let spec = &rocks.spec;
    Some(
        (0..spec.variants.max(1))
            .map(|variant| {
                let seed = spec.seed.wrapping_add(variant * 131);
                let mut levels = Vec::new();
                let mut kind_levels = Vec::new();
                for rings in [16, 10, 6, 4] {
                    let mesh = rocks::boulder(spec.radius, seed, rings);
                    let triangles = mesh.indices().map_or(0, |indices| indices.len() / 3) as u32;
                    levels.push(vec![(meshes.add(mesh), material.clone())]);
                    kind_levels.push(Level {
                        mesh: String::new(),
                        triangles,
                    });
                }
                Prototype {
                    kind: Kind {
                        name: format!("{}-{variant}", spec.id),
                        radius: spec.radius,
                        levels: kind_levels,
                        whole_within: 0.0,
                    },
                    levels,
                }
            })
            .collect(),
    )
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let share = ((value - low) / (high - low)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// How well a growth rule's plants do at `at` on the ground of `map`.
fn fitness_of(
    map: &bevy_terrain2::TerrainData,
    rule: &GrowthSpec,
    seed: u32,
    at: Vec2,
) -> Option<Fitness> {
    let field = &map.field;
    if !field.covers(at) {
        return None;
    }
    let normal = field.normal_at(at);
    let slope = normal.y.clamp(-1.0, 1.0).acos().to_degrees();
    if slope < rule.slope[0] || slope > rule.slope[1] {
        return None;
    }
    let mut chance = if rule.on.is_empty() {
        1.0
    } else {
        rule.on
            .iter()
            .map(|(layer, how_well)| map.layer_at(layer, at) * how_well)
            .sum::<f32>()
            .min(1.0)
    };
    for mark in &rule.avoid {
        chance *= 1.0 - field.mark_at(mark, at);
    }
    if rule.patches > 0.0 {
        let noise = (fractal(at, rule.patch_metres, 3, 0.5, seed) + 1.0) * 0.5;
        chance *= 1.0 - rule.patches + rule.patches * smoothstep(0.38, 0.62, noise);
    }
    (chance > 0.0).then(|| Fitness {
        height: field.height_at(at),
        normal,
        chance,
    })
}

/// Places what grows on every landscape whose ground is shaped and whose
/// species are all grown.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn plant(
    mut commands: Commands,
    landscapes: Query<(Entity, &Landscape, &TerrainMap, &Children), Without<Planted>>,
    species: Query<(&SpeciesId, Option<&Grown>)>,
    rocks: Query<&Rocks>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FoliageMaterial>>,
    mut tables: ResMut<Assets<ScatterTable>>,
) {
    for (entity, landscape, map, children) in &landscapes {
        let grown: Vec<(&SpeciesId, Option<&Grown>)> = children
            .iter()
            .filter_map(|child| species.get(child).ok())
            .collect();
        if grown.iter().any(|(_, grown)| grown.is_none()) {
            continue;
        }
        let rock_kinds: Vec<&Rocks> = children
            .iter()
            .filter_map(|child| rocks.get(child).ok())
            .collect();
        if rock_kinds
            .iter()
            .any(|kind| images.get(&kind.colour).is_none() || images.get(&kind.normal).is_none())
        {
            continue;
        }

        // Every kind of the scatter: each species' variants, then each
        // rock's.
        let mut prototypes: Vec<Prototype> = Vec::new();
        let mut kinds_of: Vec<(String, Vec<usize>)> = Vec::new();
        for (id, grown) in &grown {
            let first = prototypes.len();
            for (index, variant) in grown.unwrap().variants.iter().enumerate() {
                prototypes.push(Prototype {
                    kind: Kind {
                        name: format!("{}-{index}", id.0),
                        radius: variant.reach,
                        levels: variant
                            .triangles
                            .iter()
                            .map(|triangles| Level {
                                mesh: String::new(),
                                triangles: *triangles,
                            })
                            .collect(),
                        whole_within: 0.0,
                    },
                    levels: variant.levels.clone(),
                });
            }
            kinds_of.push((
                format!("species:{}", id.0),
                (first..prototypes.len()).collect(),
            ));
        }
        for kind in rock_kinds {
            let first = prototypes.len();
            if let Some(made) = rock_prototypes(kind, &mut images, &mut meshes, &mut materials) {
                prototypes.extend(made);
            }
            kinds_of.push((
                format!("rock:{}", kind.spec.id),
                (first..prototypes.len()).collect(),
            ));
        }

        // The rules, largest footprint first: trees before grass.
        let mut order: Vec<usize> = (0..landscape.growth.len()).collect();
        order.sort_by(|a, b| {
            landscape.growth[*b]
                .footprint
                .total_cmp(&landscape.growth[*a].footprint)
        });
        let specs: Vec<&GrowthSpec> = order
            .iter()
            .map(|index| &landscape.growth[*index])
            .collect();
        let rules: Vec<GrowthRule> = specs
            .iter()
            .map(|spec| {
                let key = match (&spec.species, &spec.rock) {
                    (Some(id), _) => format!("species:{id}"),
                    (_, Some(id)) => format!("rock:{id}"),
                    _ => String::new(),
                };
                GrowthRule {
                    kinds: kinds_of
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, kinds)| kinds.clone())
                        .unwrap_or_default(),
                    density: spec.density,
                    spacing: spec.spacing,
                    scale: spec.scale,
                    footprint: spec.footprint,
                    lean: spec.lean,
                    follow_ground: spec.follow_ground,
                    sink: spec.sink,
                }
            })
            .collect();
        let field = &map.0.field;
        let far = field.origin + (field.size - UVec2::ONE).as_vec2() * field.spacing;
        let area = Rect::from_corners(field.origin, far);
        let data = map.0.clone();
        let seed = landscape.seed;
        let placed = grow(area, &rules, seed, |rule, at| {
            fitness_of(&data, specs[rule], seed.wrapping_add(rule as u32 * 31), at)
        });
        let copies = placed.len();
        // The crowns of what is a tree (more than three metres tall) shade
        // the ground under them from the sky.
        let crowns: Vec<(Vec2, f32)> = placed
            .iter()
            .filter_map(|(kind, copy)| {
                let reach = prototypes.get(*kind)?.kind.radius * copy.scale;
                (reach > 3.0).then_some((copy.translation.xz(), reach * 0.42))
            })
            .collect();
        commands
            .entity(entity)
            .insert(bevy_terrain2::TerrainShade::of_crowns(
                field.origin,
                (field.size - UVec2::ONE).as_vec2() * field.spacing,
                1.0,
                &crowns,
                1.1,
            ));
        let table = ScatterTable::from_copies(
            16.0,
            prototypes
                .iter()
                .map(|prototype| prototype.kind.clone())
                .collect(),
            placed,
        );
        let parts = ScatterParts(
            prototypes
                .into_iter()
                .map(|prototype| prototype.levels)
                .collect(),
        );
        commands.spawn((
            Scatter {
                table: tables.add(table),
                prototypes: None,
            },
            parts,
            ChildOf(entity),
        ));
        commands.entity(entity).insert(Planted { copies });
        info!("landscape: {copies} plants and stones placed");
    }
}

/// Gives a sheet of water over a landscape its bed from the ground's
/// heights: one with a shore, or one that fills.
#[allow(clippy::type_complexity)]
pub(crate) fn lay_water(
    mut commands: Commands,
    mut waters: Query<
        (
            Entity,
            &Water,
            &GlobalTransform,
            &mut Transform,
            Option<&Fills>,
            Option<&AboveGround>,
        ),
        Without<BedGiven>,
    >,
    grounds: Query<(&TerrainMap, &GlobalTransform)>,
) {
    for (entity, water, place, mut transform, fills, above) in &mut waters {
        if !water.shore && fills.is_none() && above.is_none() {
            continue;
        }
        let mut centre = place.translation();
        if let Some(AboveGround(over)) = above {
            let Some((map, ground)) = grounds
                .iter()
                .find(|(map, ground)| map.0.field.covers(centre.xz() - ground.translation().xz()))
            else {
                continue;
            };
            let level = ground.translation().y
                + map
                    .0
                    .field
                    .height_at(centre.xz() - ground.translation().xz())
                + over;
            transform.translation.y += level - centre.y;
            centre.y = level;
            commands.entity(entity).remove::<AboveGround>();
        }
        if !water.shore && fills.is_none() {
            continue;
        }
        let Some((map, ground)) = grounds
            .iter()
            .find(|(map, ground)| map.0.field.covers(centre.xz() - ground.translation().xz()))
        else {
            continue;
        };
        let (lip, cell) = match fills {
            Some(fills) => (0.0, fills.cell_for(water.size)),
            None => (water.lip(), Bed::cell_for(water.size)),
        };
        let mut bed = Bed::empty(centre.xz(), water.size, lip, cell);
        let offset = ground.translation();
        for z in 0..bed.size.y {
            for x in 0..bed.size.x {
                let at = bed.origin + (Vec2::new(x as f32, z as f32) + 0.5) * bed.cell;
                let local = at - offset.xz();
                if map.0.field.covers(local) {
                    bed.height[(z * bed.size.x + x) as usize] =
                        offset.y + map.0.field.height_at(local);
                }
            }
        }
        commands.entity(entity).insert((bed, BedGiven));
    }
}
