//! Offline daylight detector calibration for Java 1.21.11's stock Overworld.

const DAY: u32 = 24_000;
const NOON: u32 = 6_000;
const SKY_BRIGHT_START: u32 = 133;
const SKY_BRIGHT_END: u32 = 11_867;
const SKY_DARK_START: u32 = 13_670;
const SKY_DARK_END: u32 = 22_330;
const NIGHT_LEVEL: f32 = 0.266_666_68;

/// Redstone output under the narrowly calibrated clear, open-sky conditions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DaylightDetectorOpenSkyPower {
    pub normal: u8,
    pub inverted: u8,
}

/// Evaluate a stock Java 1.21.11 Overworld daytime phase in `0..24000`.
///
/// This does not read or assert any world's weather, sky visibility, or
/// resource-pack timeline, and does not model click or tick scheduling.
/// Callers must establish those assumptions independently.
pub fn daylight_detector_open_sky_1_21_11(daytime: u32) -> Option<DaylightDetectorOpenSkyPower> {
    if daytime >= DAY {
        return None;
    }
    let level = sky_light_level(daytime);
    let inverted = ((1.0 - level) * 15.0) as u8;
    let radians = sun_degrees(daytime) * (std::f32::consts::PI / 180.0);
    let nearest_noon = if radians < std::f32::consts::PI {
        0.0
    } else {
        std::f32::consts::TAU
    };
    let adjusted = lerp(0.2, radians, nearest_noon);
    let normal = (((15 - inverted) as f32 * quantized_cos(adjusted)) + 0.5)
        .floor()
        .clamp(0.0, 15.0) as u8;
    Some(DaylightDetectorOpenSkyPower { normal, inverted })
}

fn lerp(t: f32, from: f32, to: f32) -> f32 {
    from + t * (to - from)
}

fn sky_light_level(t: u32) -> f32 {
    // Stock minecraft:day gameplay/sky_light_level, including the wrap interval.
    match t {
        SKY_BRIGHT_START..=SKY_BRIGHT_END => 1.0,
        SKY_DARK_START..=SKY_DARK_END => NIGHT_LEVEL,
        _ if t < SKY_DARK_START && t > SKY_BRIGHT_END => lerp(
            (t - SKY_BRIGHT_END) as f32 / (SKY_DARK_START - SKY_BRIGHT_END) as f32,
            1.0,
            NIGHT_LEVEL,
        ),
        _ => lerp(
            ((t + DAY - SKY_DARK_END) % DAY) as f32 / (DAY + SKY_BRIGHT_START - SKY_DARK_END) as f32,
            NIGHT_LEVEL,
            1.0,
        ),
    }
}

fn cubic(t: f64, first: f64, second: f64) -> f64 {
    let v = 1.0 - t;
    3.0 * v * v * t * first + 3.0 * v * t * t * second + t * t * t
}

fn sun_degrees(t: u32) -> f32 {
    // Stock minecraft:day visual/sun_angle: one revolution starting
    // at noon, eased by cubic_bezier(0.362, 0.241, 0.638, 0.759).
    let phase = ((t + DAY - NOON) % DAY) as f64 / DAY as f64;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..36 {
        let middle = (lo + hi) / 2.0;
        if cubic(middle, 0.362, 0.638) < phase {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    (360.0 * cubic((lo + hi) / 2.0, 0.241, 0.759)) as f32
}

fn quantized_cos(radians: f32) -> f32 {
    // The public native cosine quantizes to a 16-bit phase. Computing
    // one sine at that phase avoids a table. Direct cosine differs at
    // six detector power thresholds in the stock 24,000-tick cycle.
    let index = ((radians * 10_430.378 + 16_384.0) as u32) & 65_535;
    (f64::from(index) * std::f64::consts::TAU / 65_536.0).sin() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detector_cycle_matches_every_native_timeline_phase_fingerprint() {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for t in 0..DAY {
            let powers = daylight_detector_open_sky_1_21_11(t).unwrap();
            for value in [powers.normal, powers.inverted] {
                hash = (hash ^ u64::from(value)).wrapping_mul(0x100_0000_01b3);
            }
        }
        // FNV-1a over the two ordered power bytes per phase from the public
        // Java timeline oracle in tools/datagen/DaylightTimelineNative.java.
        assert_eq!(hash, 0x5749_635c_4e42_d82d);
        assert!(daylight_detector_open_sky_1_21_11(DAY).is_none());
        assert!(daylight_detector_open_sky_1_21_11(u32::MAX).is_none());
    }

    #[test]
    fn detector_evaluator_matches_independent_native_server_at_transitions() {
        let rows = include_str!("../../../tools/datagen/daylight-detector-transitions-1.21.11.txt");
        assert_eq!(rows.lines().count(), 168);
        for row in rows.lines() {
            let mut columns = row.split_ascii_whitespace();
            let phase = columns.next().unwrap().parse().unwrap();
            let normal = columns.next().unwrap().parse().unwrap();
            let inverted = columns.next().unwrap().parse().unwrap();
            assert_eq!(
                daylight_detector_open_sky_1_21_11(phase),
                Some(DaylightDetectorOpenSkyPower { normal, inverted }),
                "{row}"
            );
        }
    }
}
