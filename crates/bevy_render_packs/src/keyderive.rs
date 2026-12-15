//! What a publisher's one secret becomes: its signing key and the generations
//! of its distribution key. Shared by the crate and its build script (which
//! builds the keys a build carries in), so both derive them the same way.
//!
//! - The **signing key** (Ed25519 seed) is `BLAKE3-derive("brt seal signing
//!   key v1", secret)`: one identity for every pack the publisher seals.
//! - **Generation `g` of the distribution key** is `BLAKE3-derive("brt seal
//!   distribution key v1", secret ‖ g)`. Its id is `<name>-g<g>`. A pack is
//!   sealed under the current generation; a build carries several, so packs
//!   sealed under the last few still open, and rotating is a matter of the
//!   calendar, not of new files.
//! - The **current generation** is the number of whole rotation periods since
//!   the rotation's start date (`0` with rotation off).

/// The signing key's seed.
pub fn signing_seed(secret: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key("brt seal signing key v1", secret)
}

/// Generation `generation` of the distribution key.
pub fn distribution_key(secret: &[u8; 32], generation: u32) -> [u8; 32] {
    let mut material = [0u8; 36];
    material[..32].copy_from_slice(secret);
    material[32..].copy_from_slice(&generation.to_le_bytes());
    blake3::derive_key("brt seal distribution key v1", &material)
}

/// The id a generation of `name`'s distribution key goes by.
pub fn key_id(name: &str, generation: u32) -> String {
    format!("{name}-g{generation}")
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date.
pub fn days_from_date(text: &str) -> Option<i64> {
    let mut parts = text.trim().split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Days since 1970-01-01, now.
pub fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| (since.as_secs() / 86_400) as i64)
}

/// The generation in force on `day`: whole periods of `period_days` since
/// `start_day`, never below 0.
pub fn generation_on(day: i64, start_day: i64, period_days: u32) -> u32 {
    if period_days == 0 || day < start_day {
        return 0;
    }
    ((day - start_day) / i64::from(period_days)).min(i64::from(u32::MAX)) as u32
}
