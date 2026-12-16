//! Owned reference harness, not a production save admission or durability fence.
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

use morecore_types::{ChunkPos, GameMode};

use super::{
    persistent_chunks::{PersistentChunks, RestoreResult},
    player_io::PlayerIo,
    playerdata::PlayerData,
    region::Region,
    regions::Regionizer,
    world::WorldInfo,
    world_disk::WorldDisk,
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Exclusive borrows prevent fixture producers from queueing anything new
/// while acknowledgements are collected. A live coordinator needs its own
/// incarnation-bound reservation and must not infer it from these booleans.
struct Drain<'a> {
    player: &'a mut PlayerIo,
    terrain: &'a mut PersistentChunks,
    uuid: u128,
    connection: u64,
    terrain_read: bool,
}

impl Drain<'_> {
    fn pump_player(&mut self) -> io::Result<()> {
        assert!(self.player.advance()?.is_empty());
        Ok(())
    }

    fn pump_terrain(&mut self, regions: &mut Regionizer<Region>, world: &WorldInfo) -> io::Result<()> {
        self.terrain.poll_completions(regions, world, 1)?;
        if let Some(reply) = self.terrain.take_restore_probe(self.connection) {
            assert_eq!(reply, RestoreResult::Missing);
            self.terrain_read = true;
        }
        Ok(())
    }

    fn ready(&self) -> bool {
        self.terrain_read && self.terrain.is_drained() && self.player.participant_is_drained(self.uuid)
    }
}

fn wait(mut advance: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !advance() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn actual_pair_workers_require_both_delivered_acknowledgements_in_either_order() {
    for player_first in [true, false] {
        let fixture = Fixture(
            std::env::temp_dir().join(format!("morecore-pair-drain-{:032x}", rand::random::<u128>())),
        );
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, 0);
        let mut player = PlayerIo::start(&fixture.0).unwrap();
        let mut terrain = PersistentChunks::start(&fixture.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let uuid = 42;
        player.queue_save(PlayerData::new(
            uuid,
            [-15.5, 65.0, 0.0],
            [0.0; 2],
            GameMode::Survival,
            world.dimension.key(),
        ));
        assert!(terrain.try_restore_probe(41, target, &world).unwrap());
        terrain.cancel_restore_probe(41);
        assert!(terrain.try_restore_probe(42, target, &world).unwrap());
        {
            let mut drain = Drain {
                player: &mut player,
                terrain: &mut terrain,
                uuid,
                connection: 42,
                terrain_read: false,
            };
            assert!(!drain.ready());
            assert_eq!(drain.terrain.take_restore_probe(42), None);
            if player_first {
                wait(|| {
                    drain.pump_player().unwrap();
                    drain.player.participant_is_drained(uuid)
                });
                assert!(!drain.ready());
                wait(|| {
                    drain.pump_terrain(&mut regions, &world).unwrap();
                    drain.ready()
                });
            } else {
                wait(|| {
                    drain.pump_terrain(&mut regions, &world).unwrap();
                    drain.terrain_read
                });
                assert!(!drain.ready());
                wait(|| {
                    drain.pump_player().unwrap();
                    drain.ready()
                });
            }
            assert_eq!(drain.terrain.take_restore_probe(41), None);
            assert_eq!(drain.terrain.take_restore_probe(42), None);
        }
        player.finish().unwrap();
        drop(terrain);
        assert_eq!(regions.iter().count(), 0);
        assert!(!fixture.0.join("region/r.-1.0.mca").exists());
        let saved = WorldDisk::open(&fixture.0)
            .unwrap()
            .load_player(uuid)
            .unwrap()
            .unwrap();
        assert_eq!(saved.position, [-15.5, 65.0, 0.0]);
    }
}
