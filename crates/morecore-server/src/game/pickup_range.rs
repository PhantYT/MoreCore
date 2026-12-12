//! Narrow walking-player and item AABB contact for ground pickup.

const HORIZONTAL: f64 = 0.3 + 1.0 + 0.125;
const BELOW_FEET: f64 = 0.5 + 0.25;

/// Expand a standard player body by one block horizontally and half a
/// block vertically, then intersect the quarter-block item box. The item
/// position is its bottom center. Unsupported poses still use the existing
/// standing/sneaking approximation; no wall/path or pickup-delay policy changes.
pub(super) fn touches([x, y, z]: [f64; 3], sneaking: bool, [ix, iy, iz]: [f64; 3]) -> bool {
    let above_feet = if sneaking { 1.5 } else { 1.8 } + 0.5;
    (x - ix).abs() < HORIZONTAL
        && (z - iz).abs() < HORIZONTAL
        && (iy - y) > -BELOW_FEET
        && (iy - y) < above_feet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_contact_accepts_diagonal_box_corner_but_rejects_vertical_or_face_gaps() {
        let feet = [0.0, 4.0, 0.0];
        assert!(touches(feet, false, [1.2, 4.125, -1.2]));
        assert!(!touches(feet, false, [HORIZONTAL, 4.125, 1.2]));
        assert!(touches(feet, false, [0.0, 3.251, 0.0]));
        assert!(!touches(feet, false, [0.0, 3.25, 0.0]));
        assert!(touches(feet, false, [0.0, 6.1, 0.0]));
        assert!(!touches(feet, true, [0.0, 6.1, 0.0]));
        assert!(!touches(feet, false, [f64::NAN, 4.125, 0.0]));
    }
}
