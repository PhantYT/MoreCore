//! Bounded Java 1.21.11 scalar density-router primitives, not wired to terrain.

/// A height-based density ramp, clamped outside the configured Y interval.
#[derive(Clone, Copy, Debug)]
pub struct YClampedGradient {
    from_y: i32,
    to_y: i32,
    from: f64,
    to: f64,
}

impl YClampedGradient {
    /// Supports -2032..=2032 heights and finite densities in -64..=64.
    pub fn new(from_y: i32, to_y: i32, from: f64, to: f64) -> Option<Self> {
        if from_y >= to_y
            || !(-2032..=2032).contains(&from_y)
            || !(-2032..=2032).contains(&to_y)
            || !(-64.0..=64.0).contains(&from)
            || !(-64.0..=64.0).contains(&to)
        {
            return None;
        }
        Some(Self {
            from_y,
            to_y,
            from,
            to,
        })
    }

    pub fn sample(&self, y: i32) -> f64 {
        let t = (f64::from(y) - f64::from(self.from_y)) / (f64::from(self.to_y) - f64::from(self.from_y));
        if t < 0.0 {
            self.from
        } else if t > 1.0 {
            self.to
        } else {
            // At the exact upper endpoint Java still evaluates the lerp.
            self.from + t * (self.to - self.from)
        }
    }
}

/// Java's finite density squeeze, which saturates at ±11/24.
pub fn squeeze(value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let x = value.clamp(-1.0, 1.0);
    Some(x / 2.0 - x * x * x / 24.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_1_21_11_density_gradient_and_squeeze() {
        let fixtures = include_str!("../../../tools/datagen/worldgen-density-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 99);
        let gradients = [
            (-64, 320, 1.5, -1.5),
            (12, 15, 0.9, -0.35),
            (-2032, 2031, -0.24, 2.4),
            (-80, 100, 0.2, 0.8),
        ];
        let bits = |word| u64::from_str_radix(word, 16).unwrap();
        for row in fixtures.lines() {
            let mut fields = row.split_ascii_whitespace();
            match fields.next().unwrap() {
                "grad" => {
                    let i: usize = fields.next().unwrap().parse().unwrap();
                    let y: i32 = fields.next().unwrap().parse().unwrap();
                    let (a, b, from, to) = gradients[i];
                    let sample = YClampedGradient::new(a, b, from, to).unwrap().sample(y);
                    assert_eq!(sample.to_bits(), bits(fields.next().unwrap()), "{row}");
                }
                "squeeze" => {
                    let input = f64::from_bits(bits(fields.next().unwrap()));
                    assert_eq!(
                        squeeze(input).unwrap().to_bits(),
                        bits(fields.next().unwrap()),
                        "{row}"
                    );
                }
                _ => panic!("unexpected fixture row {row}"),
            }
            assert!(fields.next().is_none());
        }
    }

    #[test]
    fn rejects_invalid_gradient_and_nonfinite_squeeze() {
        assert!(YClampedGradient::new(0, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(1, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(-2033, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(0, 2080, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(0, 1, f64::NAN, 1.0).is_none());
        assert!(YClampedGradient::new(0, 1, 0.0, 65.0).is_none());
        assert_eq!(squeeze(f64::NAN), None);
        assert_eq!(squeeze(f64::INFINITY), None);
    }
}
