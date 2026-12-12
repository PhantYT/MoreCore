//! A narrowly authenticated vertical bucket hit on one supported waterlogged block.

use morecore_data::BlockState;
use morecore_types::BlockPos;

pub fn aimed_dry_slab(
    eye: [f64; 3],
    pitch: f32,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    aimed_transition(eye, pitch, true, false, loaded)
}

pub fn aimed_wet_block(
    eye: [f64; 3],
    pitch: f32,
    allow_campfire: bool,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    aimed_transition(eye, pitch, false, allow_campfire, loaded)
}

fn aimed_transition(
    eye: [f64; 3],
    pitch: f32,
    fill: bool,
    allow_campfire: bool,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    if pitch != 90.0
        || !eye
            .into_iter()
            .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 3e7)
    {
        return None;
    }
    let [x, y, z] = eye;
    let (x, z) = (x.floor() as i32, z.floor() as i32);
    // Include a full-height slab face exactly at the reach boundary.
    let last_y = (y - 5.0 - 1e-9).floor() as i32;
    for cy in (last_y..=y.floor() as i32).rev() {
        let pos = BlockPos::new(x, cy, z);
        let slab = loaded(pos).filter(|s| s.is_valid())?;
        if slab.is_air() {
            continue;
        }
        if slab.get("waterlogged") != Some(if fill { "false" } else { "true" }) {
            return None;
        }
        let top = match slab.block().name {
            "stone_slab" | "oak_slab" => match slab.get("type") {
                Some("top") => 1.0,
                Some("bottom") => 0.5,
                _ => return None,
            },
            "campfire" | "soul_campfire" if allow_campfire && !fill => 7.0 / 16.0,
            _ => return None,
        };
        let distance = y - (f64::from(cy) + top);
        return (0.0..=5.0)
            .contains(&distance)
            .then(|| {
                slab.with("waterlogged", if fill { "true" } else { "false" })
                    .map(|next| (pos, next))
            })
            .flatten();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_oak_single_slab_transitions_keep_the_half_and_reject_double() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        for half in ["bottom", "top"] {
            let dry = BlockState::parse(&format!("oak_slab[type={half},waterlogged=false]")).unwrap();
            let wet = dry.with("waterlogged", "true").unwrap();
            assert_eq!(
                aimed_dry_slab(eye, 90.0, |q| Some(if q == p { dry } else { BlockState::AIR })),
                Some((p, wet))
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                Some((p, dry))
            );
        }
        let double = BlockState::parse("oak_slab[type=double,waterlogged=false]").unwrap();
        assert_eq!(
            aimed_dry_slab(eye, 90.0, |q| Some(if q == p { double } else { BlockState::AIR })),
            None
        );
    }

    #[test]
    fn contained_campfire_drain_keeps_exact_facing_signal_and_extinguished_state() {
        let p = BlockPos::new(0, 3, 0);
        let eye = [0.5, 8.4375, 0.5];
        for name in ["campfire", "soul_campfire"] {
            let wet = BlockState::parse(&format!(
                "{name}[facing=east,signal_fire=true,lit=false,waterlogged=true]"
            ))
            .unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let loaded = |q| Some(if q == p { wet } else { BlockState::AIR });
            assert_eq!(aimed_wet_block(eye, 90.0, true, loaded), Some((p, dry)));
            assert_eq!(aimed_wet_block(eye, 90.0, false, loaded), None);
            assert_eq!(aimed_wet_block([0.5, 8.4376, 0.5], 90.0, true, loaded), None);
            assert_eq!(
                aimed_wet_block(eye, 90.0, true, |q| Some(if q == p {
                    dry
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn extracting_contained_water_keeps_the_exact_slab_half() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        for half in ["bottom", "top"] {
            let wet = BlockState::parse(&format!("stone_slab[type={half},waterlogged=true]")).unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                Some((p, dry))
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    dry
                } else {
                    BlockState::AIR
                })),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 0.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn vertical_use_preserves_half_and_refuses_double_wet_unknown_and_occluded() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        let bottom = BlockState::parse("stone_slab[type=bottom,waterlogged=false]").unwrap();
        let top = bottom.with("type", "top").unwrap();
        for dry in [bottom, top] {
            let wet = dry.with("waterlogged", "true").unwrap();
            let read = |q| Some(if q == p { dry } else { BlockState::AIR });
            assert_eq!(aimed_dry_slab(eye, 90.0, read), Some((p, wet)));
            assert_eq!(aimed_dry_slab(eye, 0.0, read), None);
            assert_eq!(aimed_dry_slab(eye, 90.0, |_| None), None);
            assert_eq!(
                aimed_dry_slab(eye, 90.0, |q| if q.y == 4 { Some(dry) } else { read(q) }),
                Some((BlockPos::new(4, 4, 5), wet))
            );
        }
        let read = |q| Some(if q == p { top } else { BlockState::AIR });
        assert!(aimed_dry_slab([4.5, 9.0, 5.5], 90.0, read).is_some());
        assert_eq!(aimed_dry_slab([4.5, 9.1, 5.5], 90.0, read), None);
        for b in [
            "stone",
            "stone_slab[type=double,waterlogged=false]",
            "stone_slab[type=bottom,waterlogged=true]",
        ] {
            let blocked = BlockState::parse(b).unwrap();
            assert_eq!(
                aimed_dry_slab(eye, 90.0, |q| Some(if q.y == 4 {
                    blocked
                } else if q == p {
                    bottom
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }
}
