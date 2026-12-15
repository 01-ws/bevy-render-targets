//! Weather for Bevy.
//!
//! One resource, [`Weather`], says what the weather is and where it is
//! heading: [`Weather::set`] names a [`WeatherKind`] and how long the change
//! takes. Everything that shows weather reads that one state:
//!
//! - **Rain** ([`rain`]): streaks around every [`WeatherCamera`], leaning with
//!   the wind, and not drawn under a roof.
//! - **Wet surfaces** ([`wet`]): the scene's materials darken and gloss over
//!   as they get wet, and dry again afterwards.
//! - **Fog**: a [`DistanceFog`] on every [`WeatherCamera`], as bright as the
//!   daylight makes it, and thin for a camera that is under a roof
//!   ([`Shelter`]).
//! - **Light**: how much of the sun ([`Weather::sun_through`]) and of the
//!   sky ([`Weather::sky_through`]) the clouds let down, how much of the sky
//!   they cover ([`Weather::cloud_cover`]), and a flash of lightning
//!   ([`Weather::flash`]). A [`WeatherSun`] light is dimmed here; an
//!   application with its own day cycle reads the numbers and applies them
//!   itself.
//! - **Wind** ([`Weather::wind`]): for whatever sways, drifts or leans.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_weather::{Weather, WeatherCamera, WeatherKind, WeatherPlugin};
//!
//! App::new()
//!     .add_plugins((DefaultPlugins, WeatherPlugin::default()))
//!     .add_systems(Startup, |mut commands: Commands, mut weather: ResMut<Weather>| {
//!         commands.spawn((Camera3d::default(), WeatherCamera));
//!         // Rain, arriving over half a minute.
//!         weather.set(WeatherKind::Rain, 30.0);
//!     })
//!     .run();
//! ```
//!
//! Distances are metres and the up axis is Y.

use bevy::{
    camera::Exposure,
    pbr::{DistanceFog, FogFalloff},
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayCastVisibility},
    prelude::*,
};

pub mod rain;
pub mod wet;

pub use rain::RainCover;
pub use wet::WetSurfaces;

/// Adds [`Weather`] and everything that shows it.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeatherPlugin {
    /// The render layer the rain is drawn on, 0 unless said. A camera that
    /// should not see rain (a reflection capture, a minimap) leaves this
    /// layer out.
    pub rain_layer: usize,
}

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Weather>()
            .add_systems(
                Update,
                (advance, dim_sun, find_shelter, fog)
                    .chain()
                    .in_set(WeatherSystems),
            )
            .add_plugins((
                rain::RainPlugin {
                    layer: self.rain_layer,
                },
                wet::WetPlugin,
            ));
    }
}

/// The systems that move [`Weather`] on and apply it, in `Update`. Read the
/// weather after this set to have this frame's values.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WeatherSystems;

/// A camera that is out in the weather: it sees rain and fog.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct WeatherCamera;

/// How far a [`WeatherCamera`] is under a roof: 0 in the open, 1 indoors.
/// The plugin keeps it, by looking straight up from the camera a few times a
/// second while there is weather to be sheltered from, and eases it over a
/// second so that walking through a door does not switch the mist off.
///
/// Mist is thin indoors. What is seen through a window from indoors is then
/// in thin mist too: the fog is one setting for the whole view.
///
/// The look upwards is a ray against the scene's meshes as the CPU has them
/// (`MeshRayCast`). A scene whose meshes are kept on the GPU only is always
/// "in the open"; say so yourself then, with [`Shelter::held`], which the
/// plugin leaves as it is.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct Shelter {
    amount: f32,
    held: bool,
    /// What the last look upwards found.
    roofed: bool,
}

impl Shelter {
    /// A shelter the application decides: `amount` (0 in the open to 1 under
    /// a roof) stays until this component is replaced.
    pub fn held(amount: f32) -> Self {
        Self {
            amount: amount.clamp(0.0, 1.0),
            held: true,
            roofed: amount > 0.5,
        }
    }

    /// 0 in the open to 1 under a roof.
    pub fn sheltered(&self) -> f32 {
        self.amount
    }
}

/// A roof higher than this above the camera is the sky, in metres.
const ROOF: f32 = 60.0;
/// Seconds between two looks upwards.
const LOOK_EVERY: f32 = 0.25;
/// What is left of the mist's density indoors.
const INDOOR_MIST: f32 = 0.1;

/// A directional light the weather dims: its illuminance is
/// `clear_illuminance` times [`Weather::sun_through`]. For an application
/// that sets its sun's illuminance itself every frame, leave this off and
/// multiply by [`Weather::sun_through`] there.
#[derive(Component, Clone, Copy, Debug)]
pub struct WeatherSun {
    /// The light's illuminance under a clear sky, in lux.
    pub clear_illuminance: f32,
}

/// The kinds of weather there are names for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WeatherKind {
    #[default]
    Clear,
    Overcast,
    Drizzle,
    Rain,
    Storm,
    Fog,
}

impl WeatherKind {
    pub const ALL: [Self; 6] = [
        Self::Clear,
        Self::Overcast,
        Self::Drizzle,
        Self::Rain,
        Self::Storm,
        Self::Fog,
    ];

    /// The name in settings and on a command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Overcast => "overcast",
            Self::Drizzle => "drizzle",
            Self::Rain => "rain",
            Self::Storm => "storm",
            Self::Fog => "fog",
        }
    }

    /// The name on a menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Overcast => "Overcast",
            Self::Drizzle => "Drizzle",
            Self::Rain => "Rain",
            Self::Storm => "Storm",
            Self::Fog => "Fog",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(name.trim()))
    }

    /// What this kind of weather is, in numbers.
    pub fn conditions(self) -> Conditions {
        let (cloud_cover, rain, visibility, wind, lightning) = match self {
            Self::Clear => (0.0, 0.0, f32::INFINITY, 2.0, 0.0),
            Self::Overcast => (0.92, 0.0, 6000.0, 3.0, 0.0),
            Self::Drizzle => (0.95, 0.25, 1200.0, 3.0, 0.0),
            Self::Rain => (1.0, 0.6, 400.0, 6.0, 0.0),
            Self::Storm => (1.0, 1.0, 180.0, 14.0, 6.0),
            Self::Fog => (0.85, 0.0, 45.0, 0.5, 0.0),
        };
        Conditions {
            cloud_cover,
            rain,
            visibility,
            wind,
            lightning,
        }
    }
}

/// The weather in numbers. A [`WeatherKind`] is a set of these; a game with
/// weather of its own gives [`Weather::set_conditions`] any other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditions {
    /// How much of the sky is cloud at the least, 0 to 1.
    pub cloud_cover: f32,
    /// How hard it rains, 0 (dry) to 1 (a downpour).
    pub rain: f32,
    /// How far one can see through the air, in metres. Infinite: no fog.
    pub visibility: f32,
    /// Wind speed, metres per second.
    pub wind: f32,
    /// Lightning flashes per minute.
    pub lightning: f32,
}

impl Conditions {
    /// The conditions `share` of the way from `self` to `to`. Visibility is
    /// blended as the fog's density, so that fog thickens evenly.
    pub fn toward(self, to: Self, share: f32) -> Self {
        let share = share.clamp(0.0, 1.0);
        let lerp = |from: f32, to: f32| from + (to - from) * share;
        let density = lerp(1.0 / self.visibility, 1.0 / to.visibility);
        Self {
            cloud_cover: lerp(self.cloud_cover, to.cloud_cover),
            rain: lerp(self.rain, to.rain),
            visibility: if density > 0.0 {
                1.0 / density
            } else {
                f32::INFINITY
            },
            wind: lerp(self.wind, to.wind),
            lightning: lerp(self.lightning, to.lightning),
        }
    }
}

/// How long a dry surface takes to be wet through in a downpour, and a wet
/// one to dry, in seconds.
const WETTING: f32 = 12.0;
const DRYING: f32 = 180.0;

/// The weather: what it is now, and what it is turning into.
#[derive(Resource, Clone, Debug)]
pub struct Weather {
    /// The kind last asked for; `None` after [`Weather::set_conditions`].
    kind: Option<WeatherKind>,
    from: Conditions,
    to: Conditions,
    now: Conditions,
    /// Seconds into the change, and how long it takes.
    elapsed: f32,
    duration: f32,
    /// Where the wind blows to, on the ground (x, z), a unit vector.
    pub wind_direction: Vec2,
    wetness: f32,
    flash: f32,
    /// How many strokes of lightning there have been.
    flashes: u32,
    /// Seconds to the next flash, and the seconds since the last one began.
    next_flash: f32,
    since_flash: f32,
    random: u32,
    /// Hold the weather still: nothing changes, wets, dries or flashes. For
    /// a capture that has to come out the same twice.
    pub frozen: bool,
}

impl Default for Weather {
    fn default() -> Self {
        let clear = WeatherKind::Clear.conditions();
        Self {
            kind: Some(WeatherKind::Clear),
            from: clear,
            to: clear,
            now: clear,
            elapsed: 0.0,
            duration: 0.0,
            wind_direction: Vec2::new(0.8, 0.6),
            wetness: 0.0,
            flash: 0.0,
            flashes: 0,
            next_flash: 4.0,
            since_flash: f32::INFINITY,
            random: 0x9e37_79b9,
            frozen: false,
        }
    }
}

impl Weather {
    /// Turns the weather into `kind` over `seconds`. With 0 it is there at
    /// once, the ground as wet or as dry as that weather leaves it.
    pub fn set(&mut self, kind: WeatherKind, seconds: f32) {
        self.set_conditions(kind.conditions(), seconds);
        self.kind = Some(kind);
    }

    /// As [`Weather::set`], for conditions with no name.
    pub fn set_conditions(&mut self, conditions: Conditions, seconds: f32) {
        self.kind = None;
        self.from = self.now;
        self.to = conditions;
        self.elapsed = 0.0;
        self.duration = seconds.max(0.0);
        if self.duration == 0.0 {
            self.now = conditions;
            self.wetness = if conditions.rain > 0.0 { 1.0 } else { 0.0 };
            self.flash = 0.0;
        }
    }

    /// The kind of weather last asked for, if it has a name.
    pub fn kind(&self) -> Option<WeatherKind> {
        self.kind
    }

    /// The weather as it is this frame.
    pub fn conditions(&self) -> Conditions {
        self.now
    }

    /// The weather has become what was asked for.
    pub fn settled(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// How wet surfaces are, 0 to 1. It follows the rain slowly.
    pub fn wetness(&self) -> f32 {
        self.wetness
    }

    /// The wind over the ground (x, z), metres per second.
    pub fn wind(&self) -> Vec2 {
        self.wind_direction.normalize_or_zero() * self.now.wind
    }

    /// The share of the sky that is cloud, given the share a clear day has.
    pub fn cloud_cover(&self, clear_day: f32) -> f32 {
        clear_day.max(self.now.cloud_cover).clamp(0.0, 1.0)
    }

    /// The share of the sun's direct light that reaches the ground: 1 under
    /// a clear sky, next to nothing under a closed one.
    pub fn sun_through(&self) -> f32 {
        let closed = smoothstep(0.45, 0.95, self.now.cloud_cover);
        1.0 - 0.97 * closed
    }

    /// The share of the sky's light that reaches the ground. A closed sky
    /// is about as bright as an open one; a raining one is darker.
    pub fn sky_through(&self) -> f32 {
        1.0 - 0.65 * self.now.rain
    }

    /// Lightning's light this frame, 0 to 1.
    pub fn flash(&self) -> f32 {
        self.flash
    }

    /// How many strokes of lightning there have been since the start. A
    /// stroke is over in a tenth of a second: whoever wants to know that
    /// there was one (a sound, a test) counts these.
    pub fn flashes(&self) -> u32 {
        self.flashes
    }

    /// What to multiply the sun's colour by, where the sky's light is made
    /// from the sun's by a clear-sky model (Bevy's atmosphere): 1 under a
    /// clear sky, towards orange as the sky closes.
    ///
    /// Light that comes down through cloud is the sun's own white. A
    /// clear-sky model knows no cloud: it turns whatever sun it is given
    /// into blue sky light, and a street under a closed sky is lit blue.
    /// Tinting the sun the other way first makes that sky light come out
    /// white. The direct sun goes orange with it, which shows little: there
    /// is next to none of it under the cloud that calls for this
    /// ([`Weather::sun_through`]).
    pub fn cloud_tint(&self) -> Vec3 {
        let closed = smoothstep(0.45, 0.95, self.now.cloud_cover);
        Vec3::ONE.lerp(Vec3::new(1.0, 0.74, 0.5), closed)
    }

    /// Moves the weather on by `seconds`. The plugin calls this each frame.
    pub fn advance(&mut self, seconds: f32) {
        if self.frozen || seconds <= 0.0 {
            return;
        }
        if self.elapsed < self.duration {
            self.elapsed = (self.elapsed + seconds).min(self.duration);
            self.now = self
                .from
                .toward(self.to, smoothstep(0.0, 1.0, self.elapsed / self.duration));
        }

        let rain = self.now.rain;
        if rain > 0.0 {
            // A drizzle wets the ground too; it takes longer.
            self.wetness += seconds / WETTING * (0.3 + 0.7 * rain);
        } else {
            self.wetness -= seconds / DRYING;
        }
        self.wetness = self.wetness.clamp(0.0, 1.0);

        self.since_flash += seconds;
        if self.now.lightning > 0.0 {
            self.next_flash -= seconds;
            if self.next_flash <= 0.0 {
                self.since_flash = 0.0;
                self.flashes += 1;
                // Flashes come in no rhythm: between a third and twice the
                // average gap.
                let gap = 60.0 / self.now.lightning;
                self.next_flash = gap * (0.33 + 1.67 * self.next_random());
            }
        }
        self.flash = flash_at(self.since_flash);
    }

    fn next_random(&mut self) -> f32 {
        // xorshift32
        let mut x = self.random;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.random = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// A flash is two strokes: a bright one, and a fainter one 0.18 s later.
fn flash_at(seconds: f32) -> f32 {
    let stroke = |since: f32, length: f32| {
        if (0.0..length).contains(&since) {
            1.0 - since / length
        } else {
            0.0
        }
    };
    stroke(seconds, 0.09).max(0.55 * stroke(seconds - 0.18, 0.22))
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn advance(time: Res<Time>, mut weather: ResMut<Weather>) {
    weather.advance(time.delta_secs());
}

fn dim_sun(weather: Res<Weather>, mut suns: Query<(&WeatherSun, &mut DirectionalLight)>) {
    for (sun, mut light) in &mut suns {
        let illuminance = sun.clear_illuminance * weather.sun_through();
        if (light.illuminance - illuminance).abs() > 1e-3 * illuminance.max(1.0) {
            light.illuminance = illuminance;
        }
    }
}

/// The daylight the weather is seen in, as the luminance of a white surface
/// lying in the open, in nits: what fog and rain are lit by. Taken from the
/// brightest directional light there is, whose illuminance is read as that
/// of a clear day (so do not dim it by [`Weather::sun_through`] twice: a
/// [`WeatherSun`] is read by its `clear_illuminance`).
pub(crate) fn daylight_nits(
    weather: &Weather,
    lights: &Query<(&DirectionalLight, &GlobalTransform, Option<&WeatherSun>), Without<RainCover>>,
) -> Vec3 {
    let mut best: Option<(f32, f32, Vec3)> = None;
    for (light, transform, sun) in lights {
        let lux = sun.map_or(light.illuminance, |sun| sun.clear_illuminance);
        if best.is_none_or(|(most, _, _)| lux > most) {
            let color = light.color.to_linear();
            // The light's colour as a tint: an application may carry shade
            // in it, which is not the weather's to count.
            let tint = Vec3::new(color.red, color.green, color.blue);
            let tint = tint / tint.max_element().max(1e-6);
            best = Some((lux, -transform.forward().y, tint));
        }
    }
    let Some((lux, sin_elevation, tint)) = best else {
        return Vec3::splat(NIGHT_NITS);
    };
    let direct = lux * sin_elevation.max(0.0) * weather.sun_through();
    // The sky gives about a sixth of what the sun does at noon, and goes on
    // giving a little while after the sun is down.
    let sky = lux * 0.16 * smoothstep(-0.1, 0.25, sin_elevation) * weather.sky_through();
    let nits = (direct + sky) / core::f32::consts::PI * AIR_ALBEDO;
    // Light that has been through cloud and mist is nearly white, a little
    // to the blue.
    tint.lerp(Vec3::new(0.9, 0.95, 1.0), 0.85) * nits + NIGHT_NITS
}

/// What the air sends on of the light that falls into it. Mist is not a
/// white wall: it is a grey a little above the ground's.
const AIR_ALBEDO: f32 = 0.35;

/// A visibility past which the air might as well be clear, in metres.
pub(crate) const CLEAR_AIR: f32 = 20_000.0;

/// The fog's density for a visibility: what [`FogFalloff::from_visibility`]
/// gives the scene's surfaces, for the veil over the sky to match.
pub(crate) fn fog_density(visibility: f32) -> f32 {
    match FogFalloff::from_visibility(visibility) {
        FogFalloff::Exponential { density } => density,
        _ => 0.0,
    }
}

/// What the air is lit by at night where nothing else lights it: street
/// lamps and windows somewhere, never quite nothing.
const NIGHT_NITS: f32 = 0.4;

/// Looks straight up from each weather camera for a roof.
#[allow(clippy::type_complexity)]
fn find_shelter(
    time: Res<Time>,
    weather: Res<Weather>,
    mut wait: Local<f32>,
    mut cameras: Query<(Entity, &GlobalTransform, Option<&mut Shelter>), With<WeatherCamera>>,
    rain: Query<(), With<rain::RainShell>>,
    mut ray_cast: MeshRayCast,
    mut commands: Commands,
) {
    let conditions = weather.conditions();
    // Nothing to be sheltered from: nothing to look for.
    let weathery = conditions.rain > 0.0 || conditions.visibility < CLEAR_AIR;
    let delta = time.delta_secs();
    *wait -= delta;
    let look = weathery && *wait <= 0.0;
    if look {
        *wait = LOOK_EVERY;
    }
    for (camera, transform, shelter) in &mut cameras {
        let Some(mut shelter) = shelter else {
            commands.entity(camera).insert(Shelter::default());
            continue;
        };
        if shelter.held {
            continue;
        }
        if look {
            let ray = Ray3d::new(transform.translation(), Dir3::Y);
            let not_rain = |entity: Entity| !rain.contains(entity);
            let first = |_: Entity| true;
            let settings = MeshRayCastSettings {
                visibility: RayCastVisibility::Visible,
                filter: &not_rain,
                early_exit_test: &first,
            };
            let roofed = ray_cast
                .cast_ray(ray, &settings)
                .first()
                .is_some_and(|(_, hit)| hit.distance < ROOF);
            shelter.bypass_change_detection().roofed = roofed;
        }
        let target = if shelter.roofed && weathery { 1.0 } else { 0.0 };
        let eased = shelter.amount + (target - shelter.amount) * (delta * 3.0).min(1.0);
        let eased = if (eased - target).abs() < 1e-3 {
            target
        } else {
            eased
        };
        if shelter.amount != eased {
            shelter.amount = eased;
        }
    }
}

/// The fog a [`WeatherCamera`] has when the weather is clear: the air's own haze (an
/// application keeps it, from a level's height fog, say). In clear weather it is the camera's
/// [`DistanceFog`]; the weather's mist and rain are laid on top of it. Exponential falloff is
/// what is read of it (any other counts as none under the weather).
#[derive(Component, Clone, Debug)]
pub struct ClearFog(pub DistanceFog);

/// The weather's fog laid over a clear day's: the air holds both, so their densities add, and
/// the light is each one's by its share of the density.
fn over_clear_fog(weather: &DistanceFog, clear: &DistanceFog) -> DistanceFog {
    let density = |fog: &DistanceFog| match fog.falloff {
        FogFalloff::Exponential { density } => density.max(0.0),
        _ => 0.0,
    };
    let (ours, theirs) = (density(weather), density(clear));
    let total = ours + theirs;
    if total <= 0.0 {
        return weather.clone();
    }
    let ours_color = weather.color.to_linear().to_vec3();
    let theirs_color = clear.color.to_linear().to_vec3();
    let color = (ours_color * ours + theirs_color * theirs) / total;
    DistanceFog {
        color: Color::linear_rgb(color.x, color.y, color.z),
        falloff: FogFalloff::Exponential { density: total },
        ..weather.clone()
    }
}

#[allow(clippy::type_complexity)]
fn fog(
    weather: Res<Weather>,
    lights: Query<(&DirectionalLight, &GlobalTransform, Option<&WeatherSun>), Without<RainCover>>,
    mut cameras: Query<
        (
            Entity,
            Option<&Exposure>,
            Option<&Shelter>,
            Option<&mut DistanceFog>,
            Option<&ClearFog>,
        ),
        With<WeatherCamera>,
    >,
    mut commands: Commands,
) {
    let visibility = weather.conditions().visibility;
    let foggy = visibility < CLEAR_AIR;
    let light = daylight_nits(&weather, &lights);
    for (camera, exposure, shelter, fog, clear) in &mut cameras {
        if !foggy {
            // A clear day's fog is the air's own haze, where the camera has one.
            match (clear, fog) {
                (Some(clear), Some(mut fog)) => *fog = clear.0.clone(),
                (Some(clear), None) => {
                    commands.entity(camera).insert(clear.0.clone());
                }
                (None, Some(_)) => {
                    commands.entity(camera).remove::<DistanceFog>();
                }
                (None, None) => {}
            }
            continue;
        }
        // Bevy's fog colour is what reaches the sensor: it is not exposed
        // by the shader, so it is exposed here.
        let exposure = exposure.copied().unwrap_or_default().exposure();
        let color = light * exposure;
        let mut wanted = DistanceFog {
            color: Color::linear_rgb(color.x, color.y, color.z),
            // No glow towards the lights: it would march every directional
            // light's shadow for every pixel, the rain cover's too.
            directional_light_color: Color::NONE,
            directional_light_exponent: 8.0,
            falloff: FogFalloff::from_visibility(
                visibility / (1.0 - (1.0 - INDOOR_MIST) * shelter.map_or(0.0, Shelter::sheltered)),
            ),
        };
        if let Some(clear) = clear {
            wanted = over_clear_fog(&wanted, &clear.0);
        }
        match fog {
            Some(mut fog) => *fog = wanted,
            None => {
                commands.entity(camera).insert(wanted);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_name_that_reads_back() {
        for kind in WeatherKind::ALL {
            assert_eq!(WeatherKind::from_name(kind.name()), Some(kind));
            assert_eq!(
                WeatherKind::from_name(&kind.name().to_uppercase()),
                Some(kind)
            );
        }
        assert_eq!(WeatherKind::from_name("hail"), None);
    }

    #[test]
    fn a_change_arrives_in_its_time_and_not_before() {
        let mut weather = Weather::default();
        weather.set(WeatherKind::Storm, 10.0);
        assert_eq!(weather.conditions(), WeatherKind::Clear.conditions());
        weather.advance(5.0);
        let half = weather.conditions();
        assert!(half.rain > 0.4 && half.rain < 0.6, "{half:?}");
        assert!(!weather.settled());
        weather.advance(5.0);
        assert!(weather.settled());
        assert_eq!(weather.conditions(), WeatherKind::Storm.conditions());
    }

    #[test]
    fn at_once_is_at_once_and_the_ground_with_it() {
        let mut weather = Weather::default();
        weather.set(WeatherKind::Rain, 0.0);
        assert!(weather.settled());
        assert_eq!(weather.conditions().rain, 0.6);
        assert_eq!(weather.wetness(), 1.0);
        weather.set(WeatherKind::Clear, 0.0);
        assert_eq!(weather.wetness(), 0.0);
    }

    #[test]
    fn the_ground_wets_quickly_and_dries_slowly() {
        let mut weather = Weather::default();
        weather.set(WeatherKind::Storm, 1.0);
        for _ in 0..200 {
            weather.advance(0.1);
        }
        assert_eq!(weather.wetness(), 1.0);
        weather.set(WeatherKind::Clear, 1.0);
        for _ in 0..200 {
            weather.advance(0.1);
        }
        // Twenty seconds on: still mostly wet.
        assert!(weather.wetness() > 0.85, "{}", weather.wetness());
        for _ in 0..2000 {
            weather.advance(0.1);
        }
        assert_eq!(weather.wetness(), 0.0);
    }

    #[test]
    fn fog_thickens_evenly() {
        let clear = WeatherKind::Clear.conditions();
        let fog = WeatherKind::Fog.conditions();
        let half = clear.toward(fog, 0.5);
        // Half the density is twice the distance.
        assert!((half.visibility - 90.0).abs() < 0.01, "{half:?}");
        assert_eq!(clear.toward(clear, 0.5).visibility, f32::INFINITY);
    }

    #[test]
    fn a_clear_day_s_fog_is_the_haze_and_the_weather_s_is_laid_over_it() {
        let mut app = App::new();
        app.init_resource::<Weather>().add_systems(Update, fog);
        let haze = DistanceFog {
            color: Color::linear_rgb(0.2, 0.3, 0.4),
            directional_light_color: Color::NONE,
            directional_light_exponent: 8.0,
            falloff: FogFalloff::Exponential { density: 0.001 },
        };
        let camera = app
            .world_mut()
            .spawn((WeatherCamera, ClearFog(haze.clone())))
            .id();
        let plain = app.world_mut().spawn(WeatherCamera).id();
        app.update();
        let fog = app.world().get::<DistanceFog>(camera).expect("the haze");
        assert_eq!(fog.color, haze.color);
        assert!(app.world().get::<DistanceFog>(plain).is_none());

        app.world_mut()
            .resource_mut::<Weather>()
            .set(WeatherKind::Fog, 0.0);
        app.update();
        let mist = app.world().get::<DistanceFog>(plain).unwrap().clone();
        let both = app.world().get::<DistanceFog>(camera).unwrap();
        let density = |fog: &DistanceFog| match fog.falloff {
            FogFalloff::Exponential { density } => density,
            _ => 0.0,
        };
        assert!((density(both) - (density(&mist) + 0.001)).abs() < 1e-6);

        // Clear again: the haze, and no fog where there is none.
        app.world_mut()
            .resource_mut::<Weather>()
            .set(WeatherKind::Clear, 0.0);
        app.update();
        assert_eq!(density(app.world().get::<DistanceFog>(camera).unwrap()), 0.001);
        assert!(app.world().get::<DistanceFog>(plain).is_none());
    }

    #[test]
    fn clouds_take_the_sun_before_they_take_the_sky() {
        let mut weather = Weather::default();
        assert_eq!(weather.sun_through(), 1.0);
        assert_eq!(weather.sky_through(), 1.0);
        weather.set(WeatherKind::Overcast, 0.0);
        assert!(weather.sun_through() < 0.1);
        assert_eq!(weather.sky_through(), 1.0);
        weather.set(WeatherKind::Storm, 0.0);
        assert!(weather.sky_through() < 0.4);
        // A clear day's own clouds stay.
        weather.set(WeatherKind::Clear, 0.0);
        assert_eq!(weather.cloud_cover(0.45), 0.45);
    }

    #[test]
    fn lightning_comes_only_in_a_storm_and_not_when_frozen() {
        let mut weather = Weather::default();
        weather.set(WeatherKind::Rain, 0.0);
        let mut seen = 0.0f32;
        for _ in 0..6000 {
            weather.advance(0.02);
            seen = seen.max(weather.flash());
        }
        assert_eq!(seen, 0.0);
        weather.set(WeatherKind::Storm, 0.0);
        let mut flashes = 0;
        let mut lit = false;
        for _ in 0..30_000 {
            weather.advance(0.02);
            if weather.flash() > 0.9 && !lit {
                flashes += 1;
            }
            lit = weather.flash() > 0.9;
        }
        // Ten minutes at six a minute.
        assert!((35..=90).contains(&flashes), "{flashes}");
        weather.frozen = true;
        let wetness = weather.wetness();
        for _ in 0..6000 {
            weather.advance(0.02);
        }
        assert_eq!(weather.wetness(), wetness);
    }
}
