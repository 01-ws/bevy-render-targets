//! The camera tour: a loop through the five capture points, with a fast
//! day/night cycle on top.
//!
//! - At each capture point the camera holds for a few seconds and pans slowly,
//!   from the side it arrived on toward the side it leaves by.
//! - Between them it flies at street level: up the main street and across
//!   the plaza, short hops between the points around it, and back down the
//!   main street. In flight it looks ahead along its path, and it turns to the
//!   next view as it slows down, the short way round from where it is heading.
//! - The sky runs `BISTRO_TOUR_DAYS` (default 3) full days per loop, starting
//!   at `BISTRO_TIME_HOURS` (default 10:00). The clock slows down around dusk
//!   and dawn so the lamps' staging can be seen, and speeds through noon and
//!   midnight.
//!
//! `BISTRO_BENCH_MOTION=tour` measures one loop. `BISTRO_TOUR=1`, or T, plays
//! it outside the bench.

use std::f32::consts::TAU;

use bevy::prelude::*;

use crate::{DayNight, camera_presets};

pub struct TourPlugin;

impl Plugin for TourPlugin {
    fn build(&self, app: &mut App) {
        let mut tour = Tour::new();
        if std::env::var("BISTRO_TOUR").is_ok_and(|value| value == "1") {
            tour.time = Some(0.0);
            tour.playing = true;
        }
        app.insert_resource(tour).add_systems(
            Update,
            (toggle_tour, drive_tour)
                .chain()
                .after(crate::update_camera_mode)
                .before(crate::day_night_cycle),
        );
    }
}

/// Eye height of the capture points.
const STREET: f32 = 2.9985719;
/// Seconds at each capture point.
const HOLD: f32 = 4.0;
/// How far ahead along its path the camera looks in flight, in metres.
const LOOK_AHEAD: f32 = 8.0;
/// The widest pan at a capture point, either side of its view, in degrees.
const PAN: f32 = 14.0;
/// Samples per flight, for arc length and heading.
const SAMPLES: usize = 256;
/// 0 = a steady clock; toward 1 the clock lingers at dusk and dawn.
const LINGER: f32 = 0.75;

#[derive(Resource)]
pub(crate) struct Tour {
    stops: Vec<Stop>,
    legs: Vec<Leg>,
    /// Seconds into the loop, or `None` when the tour is off.
    pub time: Option<f32>,
    /// Whether `time` advances.
    pub playing: bool,
    /// One loop, in seconds.
    pub length: f32,
    days: f32,
    /// Position of the start hour on the warped clock, in days.
    start_day: f32,
}

struct Stop {
    position: Vec3,
    yaw: f32,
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
}

impl Tour {
    fn new() -> Self {
        let presets = camera_presets();
        // Each capture point (an index into `camera_presets`) and the
        // street-level waypoints (x, z) to the next one: Bookshop, up the main
        // street (it bends below the plaza) and across the plaza to the
        // Courtyard; Archway, Le Paris Club, Terrace; back down the main street.
        const ROUTE: [(usize, &[(f32, f32)]); 5] = [
            (0, &[(7.3, -32.2), (-0.4, -16.7), (-6.5, -2.0)]),
            (1, &[]),
            (4, &[]),
            (2, &[]),
            (3, &[(-0.4, -16.7), (7.3, -32.2)]),
        ];
        let stops: Vec<Stop> = ROUTE
            .iter()
            .map(|(index, _)| {
                let transform = presets[*index];
                let forward = transform.forward();
                Stop {
                    position: transform.translation,
                    yaw: yaw_of(forward.x, forward.z),
                    pan: (0.0, 0.0),
                }
            })
            .collect();

        let paths: Vec<Vec<Vec3>> = ROUTE
            .iter()
            .enumerate()
            .map(|(i, (_, waypoints))| {
                let mut path = vec![stops[i].position];
                path.extend(waypoints.iter().map(|&(x, z)| Vec3::new(x, STREET, z)));
                path.push(stops[(i + 1) % stops.len()].position);
                path
            })
            .collect();

        let mut legs: Vec<Leg> = paths.iter().map(|path| Leg::sample(path)).collect();
        let mut stops = stops;

        // Pan each stop from the heading it arrives with toward the heading it
        // leaves with.
        let count = stops.len();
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
        }

        let length = legs.iter().map(|leg| leg.duration + HOLD).sum();
        let days = env_f32("BISTRO_TOUR_DAYS").unwrap_or(3.0).max(0.0);
        let start_hour = env_f32("BISTRO_TIME_HOURS")
            .unwrap_or(10.0)
            .rem_euclid(24.0);
        Self {
            stops,
            legs,
            time: None,
            playing: false,
            length,
            days,
            start_day: unwarp(start_hour),
        }
    }

    /// The camera at `time` seconds into the loop.
    fn camera(&self, time: f32) -> Transform {
        let mut time = time.rem_euclid(self.length);
        for (stop, leg) in self.stops.iter().zip(&self.legs) {
            if time < HOLD {
                let pan = stop
                    .pan
                    .0
                    .lerp(stop.pan.1, smoothstep(0.0, 1.0, time / HOLD));
                return pose(stop.position, stop.yaw + pan, STREET_PITCH);
            }
            time -= HOLD;
            if time < leg.duration {
                return leg.camera(time / leg.duration);
            }
            time -= leg.duration;
        }
        let stop = &self.stops[0];
        pose(stop.position, stop.yaw + stop.pan.0, STREET_PITCH)
    }

    /// The hour at `time` seconds into the loop.
    fn hour(&self, time: f32) -> f32 {
        let days = self.start_day + self.days * time / self.length;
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
            let yaw = yaw_of(chord.x, chord.z);
            yaw_ahead.push(match yaw_ahead.last() {
                Some(&previous) => unwrap_near(yaw, previous),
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
        pose(position, yaw, STREET_PITCH)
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

/// The capture points' pitch, in degrees.
const STREET_PITCH: f32 = 0.24707014;

/// Same convention as `street_tilt_camera`: yaw 0 looks down -Z.
fn pose(position: Vec3, yaw_degrees: f32, pitch_degrees: f32) -> Transform {
    let (yaw, pitch) = (yaw_degrees.to_radians(), pitch_degrees.to_radians());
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
    } else {
        tour.time = Some(0.0);
        tour.playing = true;
        info!(
            "tour: {:.0} s a loop, {} days a loop",
            tour.length, tour.days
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
    if tour.playing {
        now += time.delta_secs();
        tour.time = Some(now);
    }
    if let Ok(mut transform) = cameras.single_mut() {
        *transform = tour.camera(now);
    }
    // The tour sets the hour itself, on the default arc.
    day_night.enabled = true;
    day_night.running = false;
    day_night.reset_arc();
    day_night.time_hours = tour.hour(now);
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
        let tour = Tour::new();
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
        // Each capture point is reached exactly, facing its view.
        let presets = camera_presets();
        let mut start = 0.0;
        for (stop, leg) in tour.stops.iter().zip(&tour.legs) {
            assert!(
                presets
                    .iter()
                    .any(|p| p.translation.distance(stop.position) < 1e-4)
            );
            let camera = tour.camera(start + HOLD * 0.5);
            assert!(camera.translation.distance(stop.position) < 1e-4);
            start += HOLD + leg.duration;
        }
        assert!((start - tour.length).abs() < 1e-3);
    }
}
