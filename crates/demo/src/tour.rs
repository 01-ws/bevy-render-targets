//! The camera tour: a loop through the shown scene's static cameras (its
//! pack's `[[camera]]`s, in their order), with a fast day/night cycle on top.
//!
//! - At each camera the view holds for a few seconds and pans slowly, from
//!   the side it arrived on toward the side it leaves by.
//! - Between two cameras it flies from one to the next, and from the last
//!   back to the first. In flight it looks ahead along its path, and it turns
//!   to the next view as it slows down, the short way round from where it is
//!   heading.
//! - The sky runs `BRT_TOUR_DAYS` (default 3) full days per loop, starting
//!   at `BRT_TIME_HOURS` (default 10:00). The clock slows down around dusk
//!   and dawn so the lamps' staging can be seen, and speeds through noon and
//!   midnight.
//!
//! A scene with fewer than two cameras in different places has no tour.
//! `BRT_BENCH_MOTION=tour` measures one loop. `BRT_TOUR=1`, or T, plays
//! it outside the bench.

use std::f32::consts::TAU;

use bevy::prelude::*;

use crate::DayNight;
use crate::scenes::{SceneId, SelectedScene};

pub struct TourPlugin;

impl Plugin for TourPlugin {
    fn build(&self, app: &mut App) {
        let mut tour = Tour::of(crate::scenes::current());
        if std::env::var("BRT_TOUR").is_ok_and(|value| value == "1") && tour.exists() {
            tour.time = Some(0.0);
            tour.playing = true;
        }
        app.insert_resource(tour).add_systems(
            Update,
            (follow_scene, toggle_tour, drive_tour)
                .chain()
                .after(crate::update_camera_mode)
                .before(crate::day_night_cycle),
        );
    }
}

/// Seconds at each camera.
const HOLD: f32 = 4.0;
/// How far ahead along its path the camera looks in flight, in metres.
const LOOK_AHEAD: f32 = 8.0;
/// The widest pan at a camera, either side of its view, in degrees.
const PAN: f32 = 14.0;
/// Samples per flight, for arc length and heading.
const SAMPLES: usize = 256;
/// 0 = a steady clock; toward 1 the clock lingers at dusk and dawn.
const LINGER: f32 = 0.75;
/// Cameras closer together than this, in metres, are one stop.
const SAME_PLACE: f32 = 0.5;

#[derive(Resource)]
pub(crate) struct Tour {
    /// The scene whose cameras it goes through.
    scene: SceneId,
    stops: Vec<Stop>,
    legs: Vec<Leg>,
    /// Seconds into the loop, or `None` when the tour is off.
    pub time: Option<f32>,
    /// Whether `time` advances.
    pub playing: bool,
    /// One loop, in seconds; 0 where the scene has no tour.
    pub length: f32,
    days: f32,
    /// Position of the start hour on the warped clock, in days.
    start_day: f32,
}

struct Stop {
    position: Vec3,
    yaw: f32,
    /// Degrees the view looks up (down is negative).
    pitch: f32,
    /// Pan at arrival and at departure, in degrees from `yaw`.
    pan: (f32, f32),
}

struct Leg {
    duration: f32,
    /// Positions along the flight and their arc length.
    points: Vec<Vec3>,
    arc: Vec<f32>,
    /// Heading toward the path ahead, unwrapped, in degrees.
    yaw_ahead: Vec<f32>,
    /// How much the camera looks along its path in mid-flight, 0..1.
    look_ahead: f32,
    /// From the previous view to the next, unwrapped to stay within half a
    /// turn of the heading at each end.
    yaw_from: f32,
    yaw_to: f32,
    /// The pitch of the view it leaves and of the one it arrives at.
    pitch_from: f32,
    pitch_to: f32,
}

impl Tour {
    /// The tour of `scene`'s static cameras.
    pub(crate) fn of(scene: SceneId) -> Self {
        let cameras: Vec<Transform> = scene
            .cameras()
            .into_iter()
            .map(|camera| camera.transform)
            .collect();
        Self {
            scene,
            ..Self::through(&cameras)
        }
    }

    /// A tour through `cameras`, in their order and back to the first.
    pub(crate) fn through(cameras: &[Transform]) -> Self {
        let mut stops: Vec<Stop> = Vec::new();
        for transform in cameras {
            // One stop for cameras in one place: there is no flight between
            // them.
            if stops
                .last()
                .is_some_and(|last: &Stop| last.position.distance(transform.translation) < SAME_PLACE)
            {
                continue;
            }
            let forward = transform.forward();
            stops.push(Stop {
                position: transform.translation,
                yaw: yaw_of(forward.x, forward.z),
                pitch: forward.y.clamp(-1.0, 1.0).asin().to_degrees(),
                pan: (0.0, 0.0),
            });
        }
        if stops.len() > 1
            && stops[0].position.distance(stops[stops.len() - 1].position) < SAME_PLACE
        {
            stops.pop();
        }
        let days = env_f32("BRT_TOUR_DAYS").unwrap_or(3.0).max(0.0);
        let start_hour = env_f32("BRT_TIME_HOURS")
            .unwrap_or(10.0)
            .rem_euclid(24.0);
        let mut tour = Self {
            scene: SceneId::default(),
            stops: Vec::new(),
            legs: Vec::new(),
            time: None,
            playing: false,
            length: 0.0,
            days,
            start_day: unwarp(start_hour),
        };
        if stops.len() < 2 {
            return tour;
        }

        let count = stops.len();
        let mut legs: Vec<Leg> = (0..count)
            .map(|i| Leg::sample(&[stops[i].position, stops[(i + 1) % count].position]))
            .collect();

        // Pan each stop from the heading it arrives with toward the heading it
        // leaves with.
        for i in 0..count {
            let arriving = *legs[(i + count - 1) % count].yaw_ahead.last().unwrap();
            let leaving = legs[i].yaw_ahead[0];
            let stop = &mut stops[i];
            let mut from = wrap(arriving - stop.yaw).clamp(-PAN, PAN);
            let mut to = wrap(leaving - stop.yaw).clamp(-PAN, PAN);
            if (to - from).abs() < 12.0 {
                let middle = ((from + to) * 0.5).clamp(-PAN + 6.0, PAN - 6.0);
                let side = if to >= from { 1.0 } else { -1.0 };
                from = middle - 6.0 * side;
                to = middle + 6.0 * side;
            }
            stop.pan = (from, to);
        }
        for (i, leg) in legs.iter_mut().enumerate() {
            let (from, to) = (&stops[i], &stops[(i + 1) % count]);
            leg.yaw_from = unwrap_near(from.yaw + from.pan.1, leg.yaw_ahead[0]);
            leg.yaw_to = unwrap_near(to.yaw + to.pan.0, *leg.yaw_ahead.last().unwrap());
            leg.pitch_from = from.pitch;
            leg.pitch_to = to.pitch;
        }

        tour.length = legs.iter().map(|leg| leg.duration + HOLD).sum();
        tour.stops = stops;
        tour.legs = legs;
        tour
    }

    /// Whether the scene has a tour: two cameras in different places at least.
    pub(crate) fn exists(&self) -> bool {
        !self.stops.is_empty()
    }

    /// The camera at `time` seconds into the loop.
    fn camera(&self, time: f32) -> Transform {
        let mut time = time.rem_euclid(self.length.max(f32::EPSILON));
        for (stop, leg) in self.stops.iter().zip(&self.legs) {
            if time < HOLD {
                let pan = stop
                    .pan
                    .0
                    .lerp(stop.pan.1, smoothstep(0.0, 1.0, time / HOLD));
                return pose(stop.position, stop.yaw + pan, stop.pitch);
            }
            time -= HOLD;
            if time < leg.duration {
                return leg.camera(time / leg.duration);
            }
            time -= leg.duration;
        }
        let stop = &self.stops[0];
        pose(stop.position, stop.yaw + stop.pan.0, stop.pitch)
    }

    /// The hour at `time` seconds into the loop.
    fn hour(&self, time: f32) -> f32 {
        let days = self.start_day + self.days * time / self.length.max(f32::EPSILON);
        warp(days)
    }
}

impl Leg {
    fn sample(path: &[Vec3]) -> Self {
        // Mirrored end points, so the flight leaves and arrives along its
        // first and last hop.
        let first = path[0] * 2.0 - path[1];
        let last = path[path.len() - 1] * 2.0 - path[path.len() - 2];
        let mut controls = vec![first];
        controls.extend_from_slice(path);
        controls.push(last);

        let segments = path.len() - 1;
        let points: Vec<Vec3> = (0..=SAMPLES)
            .map(|k| {
                let v = k as f32 / SAMPLES as f32 * segments as f32;
                let segment = (v.floor() as usize).min(segments - 1);
                let c = &controls[segment..segment + 4];
                catmull_rom(c[0], c[1], c[2], c[3], v - segment as f32)
            })
            .collect();
        let mut arc = vec![0.0];
        for pair in points.windows(2) {
            arc.push(arc.last().unwrap() + pair[0].distance(pair[1]));
        }
        let length = *arc.last().unwrap();

        let mut yaw_ahead: Vec<f32> = Vec::with_capacity(points.len());
        for &s in &arc {
            let end = (s + LOOK_AHEAD).min(length);
            let chord = at(&points, &arc, end) - at(&points, &arc, (end - LOOK_AHEAD).max(0.0));
            // A flight straight up or down has no heading of its own.
            let level = chord.x.hypot(chord.z) > 1e-3;
            let yaw = yaw_of(chord.x, chord.z);
            yaw_ahead.push(match yaw_ahead.last() {
                Some(&previous) if !level => previous,
                Some(&previous) => unwrap_near(yaw, previous),
                None if !level => 0.0,
                None => yaw,
            });
        }

        // Smooth the heading, so the camera turns with the path, not with
        // each kink in it.
        for _ in 0..3 {
            yaw_ahead = box_filter(&yaw_ahead, 8);
        }

        Self {
            duration: (length / 8.0 + 2.5).clamp(4.5, 12.0),
            // Short hops mostly turn from view to view; long flights look
            // where they are going.
            look_ahead: 0.3 + 0.7 * smoothstep(10.0, 40.0, length),
            points,
            arc,
            yaw_ahead,
            yaw_from: 0.0,
            yaw_to: 0.0,
            pitch_from: 0.0,
            pitch_to: 0.0,
        }
    }

    /// The camera at `t` (0..1) through the flight.
    fn camera(&self, t: f32) -> Transform {
        let length = *self.arc.last().unwrap();
        let s = smootherstep(t) * length;
        let position = at(&self.points, &self.arc, s);
        // Look along the path in the middle of the flight; at either end, the
        // view the camera leaves or arrives at.
        let ahead = self.look_ahead * smoothstep(0.0, 0.3, t) * (1.0 - smoothstep(0.55, 1.0, t));
        let base = self.yaw_from.lerp(self.yaw_to, smoothstep(0.0, 1.0, t));
        let yaw = base.lerp(sample(&self.yaw_ahead, &self.arc, s), ahead);
        let pitch = self
            .pitch_from
            .lerp(self.pitch_to, smoothstep(0.0, 1.0, t));
        pose(position, yaw, pitch)
    }
}

/// Each value replaced by the mean of those within `radius` of it.
fn box_filter(values: &[f32], radius: usize) -> Vec<f32> {
    (0..values.len())
        .map(|k| {
            let window = &values[k.saturating_sub(radius)..(k + radius + 1).min(values.len())];
            window.iter().sum::<f32>() / window.len() as f32
        })
        .collect()
}

/// A per-sample value `s` metres along a sampled path.
fn sample(values: &[f32], arc: &[f32], s: f32) -> f32 {
    let k = arc.partition_point(|&a| a < s).clamp(1, arc.len() - 1);
    let span = arc[k] - arc[k - 1];
    let t = if span > 0.0 {
        (s - arc[k - 1]) / span
    } else {
        0.0
    };
    values[k - 1].lerp(values[k], t.clamp(0.0, 1.0))
}

/// The point `s` metres along a sampled path.
fn at(points: &[Vec3], arc: &[f32], s: f32) -> Vec3 {
    let k = arc.partition_point(|&a| a < s).clamp(1, arc.len() - 1);
    let span = arc[k] - arc[k - 1];
    let t = if span > 0.0 {
        (s - arc[k - 1]) / span
    } else {
        0.0
    };
    points[k - 1].lerp(points[k], t.clamp(0.0, 1.0))
}

/// Centripetal Catmull-Rom between `p1` and `p2`: no loops or overshoot
/// where waypoints bunch up.
fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let knot = |a: Vec3, b: Vec3| a.distance(b).sqrt().max(1e-3);
    let t0 = 0.0;
    let t1 = t0 + knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let t = t1 + (t2 - t1) * u;
    let mix = |a: Vec3, b: Vec3, ta: f32, tb: f32| {
        a * ((tb - t) / (tb - ta)) + b * ((t - ta) / (tb - ta))
    };
    let a1 = mix(p0, p1, t0, t1);
    let a2 = mix(p1, p2, t1, t2);
    let a3 = mix(p2, p3, t2, t3);
    let b1 = mix(a1, a2, t0, t2);
    let b2 = mix(a2, a3, t1, t3);
    mix(b1, b2, t1, t2)
}

/// Yaw 0 looks down -Z; pitch is in degrees up from level.
fn pose(position: Vec3, yaw_degrees: f32, pitch_degrees: f32) -> Transform {
    let (yaw, pitch) = (
        yaw_degrees.to_radians(),
        pitch_degrees.clamp(-85.0, 85.0).to_radians(),
    );
    let direction = Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        -pitch.cos() * yaw.cos(),
    );
    Transform::from_translation(position).looking_to(direction, Vec3::Y)
}

fn yaw_of(x: f32, z: f32) -> f32 {
    x.atan2(-z).to_degrees()
}

/// `degrees` in -180..180.
fn wrap(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// `degrees` plus whole turns, to be within half a turn of `near`.
fn unwrap_near(degrees: f32, near: f32) -> f32 {
    near + wrap(degrees - near)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smootherstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// The hour at `days` on a clock that lingers at 06:00 and 18:00: its rate
/// there is `1 - LINGER` times the average, and `1 + LINGER` at noon and
/// midnight.
fn warp(days: f32) -> f32 {
    let hours = 24.0 * days + LINGER * 24.0 / (2.0 * TAU) * (2.0 * TAU * days).sin();
    hours.rem_euclid(24.0)
}

/// The inverse of [`warp`], for the start hour (Newton's method; `warp` is
/// monotonic for `LINGER < 1`).
fn unwarp(hour: f32) -> f32 {
    let mut days = hour / 24.0;
    for _ in 0..20 {
        let error = wrap((warp(days) - hour) * 15.0) / 15.0;
        let slope = 24.0 * (1.0 + LINGER * (2.0 * TAU * days).cos());
        days -= error / slope;
    }
    days
}

fn env_f32(name: &str) -> Option<f32> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}

/// The tour follows the shown scene: a new scene has a tour of its own
/// cameras, and the one under way stops.
fn follow_scene(selected: Res<SelectedScene>, mut tour: ResMut<Tour>) {
    if selected.0 != tour.scene {
        if tour.time.is_some() {
            info!("tour: off, the scene changed");
        }
        *tour = Tour::of(selected.0);
    }
}

/// T starts and stops the tour outside the bench.
fn toggle_tour(
    keys: Res<ButtonInput<KeyCode>>,
    mut tour: ResMut<Tour>,
    mut day_night: ResMut<DayNight>,
) {
    if !keys.just_pressed(KeyCode::KeyT) {
        return;
    }
    if tour.time.is_some() {
        tour.time = None;
        tour.playing = false;
        day_night.enabled = false;
        day_night.running = true;
        info!("tour: off");
    } else if !tour.exists() {
        info!("tour: this scene has no two cameras to go between");
    } else {
        tour.time = Some(0.0);
        tour.playing = true;
        info!(
            "tour: {:.0} s a loop through {} cameras, {} days a loop",
            tour.length,
            tour.stops.len(),
            tour.days
        );
    }
}

/// Moves the camera and sets the hour while the tour is on.
fn drive_tour(
    time: Res<Time>,
    mut tour: ResMut<Tour>,
    mut day_night: ResMut<DayNight>,
    mut cameras: Query<&mut Transform, crate::MainView>,
) {
    let Some(mut now) = tour.time else {
        return;
    };
    if !tour.exists() {
        tour.time = None;
        tour.playing = false;
        return;
    }
    if tour.playing {
        now += time.delta_secs();
        tour.time = Some(now);
    }
    if let Ok(mut transform) = cameras.single_mut() {
        *transform = tour.camera(now);
    }
    // The tour sets the hour itself, on the default arc.
    day_night.hold_at(tour.hour(now));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_monotonic_and_lingers_at_dusk() {
        let mut previous = warp(0.0);
        let mut total = 0.0;
        for k in 1..=2400 {
            let hour = warp(k as f32 / 2400.0);
            let step = (hour - previous).rem_euclid(24.0);
            assert!(step > 0.0 && step < 0.05, "step {step} at {k}");
            total += step;
            previous = hour;
        }
        assert!((total - 24.0).abs() < 1e-2);
        // The clock runs at a quarter of its average rate at dusk, 1.75x at noon.
        let rate = |days: f32| (warp(days + 1e-3) - warp(days)) / 24e-3;
        assert!((rate(0.75) - 0.25).abs() < 0.01);
        assert!((rate(0.5) - 1.75).abs() < 0.01);
        assert!((warp(unwarp(10.0)) - 10.0).abs() < 1e-3);
        assert!((warp(unwarp(21.5)) - 21.5).abs() < 1e-3);
    }

    #[test]
    fn tour_is_continuous() {
        let tour = Tour::of(crate::scenes::current());
        assert!(tour.exists());
        let step = 1.0 / 240.0;
        let mut previous = tour.camera(0.0);
        let mut t = step;
        while t <= tour.length + step {
            let camera = tour.camera(t);
            let moved = camera.translation.distance(previous.translation);
            let turned = camera
                .rotation
                .angle_between(previous.rotation)
                .to_degrees();
            assert!(moved < 0.25, "jumped {moved} m at {t:.2} s");
            // 120 degrees a second at most.
            assert!(turned < 0.5, "turned {turned} degrees at {t:.2} s");
            previous = camera;
            t += step;
        }
        // Each of the scene's cameras is reached exactly, in its order.
        let presets = crate::camera_presets();
        assert_eq!(tour.stops.len(), presets.len());
        let mut start = 0.0;
        for ((stop, leg), preset) in tour.stops.iter().zip(&tour.legs).zip(&presets) {
            assert!(preset.translation.distance(stop.position) < 1e-4);
            let camera = tour.camera(start + HOLD * 0.5);
            assert!(camera.translation.distance(stop.position) < 1e-4);
            // Facing its view, give or take the pan.
            let facing = camera.forward().angle_between(preset.forward().as_vec3());
            assert!(facing.to_degrees() <= PAN + 0.1, "{facing}");
            start += HOLD + leg.duration;
        }
        assert!((start - tour.length).abs() < 1e-3);
    }

    #[test]
    fn a_scene_with_one_place_has_no_tour() {
        assert!(!Tour::through(&[]).exists());
        let here = Transform::from_xyz(1.0, 2.0, 3.0);
        let there = here.looking_at(Vec3::new(5.0, 2.0, 3.0), Vec3::Y);
        let tour = Tour::through(&[here, there]);
        assert!(!tour.exists());
        assert_eq!(tour.length, 0.0);
        // Two places: there and back.
        let tour = Tour::through(&[here, Transform::from_xyz(-10.0, 2.0, 3.0)]);
        assert!(tour.exists());
        assert_eq!(tour.legs.len(), 2);
    }
}
