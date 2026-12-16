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

#[test]
fn cancelled_pair_discards_both_orders_without_writes_and_allows_exact_successor() {
    use crate::{
        net::outbound::{ConnState, PlayerConn},
        profile::GameProfile,
    };
    use morecore_protocol::packets::ClientInformation;
    use morecore_types::ProtocolVersion;
    use std::{collections::BTreeMap, fs, net::Ipv4Addr, path::Path, sync::Arc};

    use super::{JoinRequest, player_io::LoginReady};

    // Include every file (not only the expected player path) so a new marker,
    // a staged image, a changed profile, or a new region all fail the comparison.
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let key = path.strip_prefix(root).unwrap().to_path_buf();
                if entry.file_type().unwrap().is_dir() {
                    files.insert(key, None);
                    walk(root, &path, files);
                } else {
                    assert!(entry.file_type().unwrap().is_file());
                    files.insert(key, Some(fs::read(path).unwrap()));
                }
            }
        }

        let mut files = BTreeMap::new();
        walk(root, root, &mut files);
        files
    }

    struct PendingPair {
        connection: u64,
        cancelled: bool,
        profile: Option<LoginReady>,
        terrain: Option<RestoreResult>,
    }

    impl PendingPair {
        fn new(connection: u64) -> Self {
            Self {
                connection,
                cancelled: false,
                profile: None,
                terrain: None,
            }
        }

        fn cancel(&mut self, player: &mut PlayerIo, terrain: &mut PersistentChunks) {
            self.cancelled = true;
            self.profile = None;
            self.terrain = None;
            player.cancel_join(self.connection);
            terrain.cancel_restore_probe(self.connection);
        }

        fn accept_profile(&mut self, reply: LoginReady) {
            assert_eq!(reply.request.id, self.connection);
            if !self.cancelled {
                assert!(self.profile.replace(reply).is_none());
            }
        }

        fn accept_terrain(&mut self, reply: RestoreResult) {
            if !self.cancelled {
                assert!(self.terrain.replace(reply).is_none());
            }
        }

        fn release(&self, player: &PlayerIo, terrain: &PersistentChunks, uuid: u128) -> bool {
            self.cancelled && player.participant_is_drained(uuid) && terrain.is_drained()
        }

        fn ready(&self) -> bool {
            !self.cancelled && self.profile.is_some() && self.terrain.is_some()
        }
    }

    for player_first in [true, false] {
        let fixture = Fixture(std::env::temp_dir().join(format!(
            "morecore-pair-drain-cancel-{:032x}",
            rand::random::<u128>()
        )));
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, 0);
        let mut player = PlayerIo::start(&fixture.0).unwrap();
        let mut terrain = PersistentChunks::start(&fixture.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let request = |id| {
            let version = ProtocolVersion::CANONICAL;
            Box::new(JoinRequest {
                id,
                profile: GameProfile::offline("PairCancelFixture"),
                version,
                address: Ipv4Addr::LOCALHOST.into(),
                conn: PlayerConn::new(tx.clone(), Arc::new(ConnState::new()), version, 1 << 20),
                info: ClientInformation {
                    locale: "en_us".into(),
                    view_distance: 2,
                    chat_mode: 0,
                    chat_colors: true,
                    skin_parts: 0x7f,
                    main_hand: 1,
                    text_filtering: false,
                    allow_server_listing: true,
                    particle_status: 0,
                },
                brand: None,
            })
        };
        let request1 = request(41);
        let uuid = request1.profile.uuid;
        let position = [-15.5, 65.0, 0.0];
        WorldDisk::open(&fixture.0)
            .unwrap()
            .save_player(&PlayerData::new(
                uuid,
                position,
                [0.0; 2],
                GameMode::Survival,
                world.dimension.key(),
            ))
            .unwrap();
        let before = snapshot(&fixture.0);
        let mut pair = PendingPair::new(41);
        player.queue_join(request1);
        assert!(player.advance().unwrap().is_empty()); // Load now genuinely admitted.
        assert!(
            terrain
                .try_restore_probe(pair.connection, target, &world)
                .unwrap()
        );
        if player_first {
            wait(|| {
                for reply in player.advance().unwrap() {
                    pair.accept_profile(reply);
                }
                pair.profile.is_some()
            });
            assert!(!terrain.is_drained());
        } else {
            wait(|| {
                terrain.poll_completions(&mut regions, &world, 1).unwrap();
                if let Some(reply) = terrain.take_restore_probe(pair.connection) {
                    pair.accept_terrain(reply);
                }
                pair.terrain.is_some()
            });
            assert!(!player.participant_is_drained(uuid));
        }
        assert!(!pair.ready());

        pair.cancel(&mut player, &mut terrain);
        let admit_successor = |pair: &PendingPair, player: &mut PlayerIo, terrain: &mut PersistentChunks| {
            if !pair.release(player, terrain, uuid) {
                return None;
            }
            player.queue_join(request(42));
            assert!(terrain.try_restore_probe(42, target, &world).unwrap());
            Some(PendingPair::new(42))
        };
        assert!(admit_successor(&pair, &mut player, &mut terrain).is_none());
        assert_eq!(snapshot(&fixture.0), before);

        wait(|| {
            for reply in player.advance().unwrap() {
                pair.accept_profile(reply); // In-flight load still delivers; never adopt it.
            }
            terrain.poll_completions(&mut regions, &world, 1).unwrap();
            assert_eq!(terrain.take_restore_probe(pair.connection), None);
            pair.release(&player, &terrain, uuid)
        });
        assert!(!pair.ready());
        assert!(pair.profile.is_none());
        assert!(pair.terrain.is_none());
        assert_eq!(snapshot(&fixture.0), before);

        let mut successor = admit_successor(&pair, &mut player, &mut terrain).unwrap();
        assert!(!successor.ready());
        wait(|| {
            for reply in player.advance().unwrap() {
                successor.accept_profile(reply);
            }
            terrain.poll_completions(&mut regions, &world, 1).unwrap();
            if let Some(reply) = terrain.take_restore_probe(successor.connection) {
                successor.accept_terrain(reply);
            }
            successor.ready()
        });
        let saved = successor.profile.unwrap().result.unwrap().unwrap();
        assert_eq!(saved.position, position);
        assert_eq!(successor.terrain, Some(RestoreResult::Missing));
        assert_eq!(snapshot(&fixture.0), before);
        assert_eq!(regions.iter().count(), 0);
        player.finish().unwrap();
    }
}
