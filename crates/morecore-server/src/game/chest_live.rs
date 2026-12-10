//! Single-world experimental coordinator. A reservation briefly pauses simulation
//! and new game events, but never blocks the tick on disk. Network keepalive and
//! previously admitted storage work remain independent. Ambiguous writes stop
//! the server before any new snapshot can replace durable state.

use std::{collections::VecDeque, io};

use morecore_protocol::packets::play::ContainerClick;
use morecore_types::{BlockPos, Dimension};

use super::{
    Game, GlobalTask, PlayerId, RegionId, Shared, WorldRuntime,
    chest_fenced_job::{FencedChestRequest, LiveChestOutcome, LiveChestReceipt, LiveChestWork},
    chest_prepare::{PreparedTransfer, prepare_transfer},
    chest_view::PreparedRetainedShift,
    player_io::LoginReady,
    storage_io::{DiskReply, SubmitFailure, Ticket},
    world_disk::StoredChunk,
};

const RESERVATION_TICKS: u64 = 20;
const MAX_WAITING_EVENTS: usize = 4096;

#[derive(Default)]
pub(super) struct LiveChestCoordinator {
    pub(super) reservation: Option<Reservation>,
    pub(super) tasks: VecDeque<GlobalTask>,
    pub(super) ready: Vec<LoginReady>,
    pub(super) poisoned: bool,
}

enum Stage {
    Drain(Box<StoredChunk>),
    Submitted(Ticket),
}

pub(super) struct Reservation {
    player: PlayerId,
    dimension: Dimension,
    region: RegionId,
    prepared: PreparedRetainedShift,
    transfer: PreparedTransfer,
    stage: Stage,
    deadline: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum ReservationLimit {
    Continue,
    CancelBeforeWrite,
    UnconfirmedWrite,
}

/// Sample the event backlog once per tick. Timeouts never turn an admitted write
/// into a retryable clean rejection.
fn reservation_limit(tick: u64, deadline: u64, waiting_events: usize, submitted: bool) -> ReservationLimit {
    if tick < deadline && waiting_events < MAX_WAITING_EVENTS {
        ReservationLimit::Continue
    } else if submitted {
        ReservationLimit::UnconfirmedWrite
    } else {
        ReservationLimit::CancelBeforeWrite
    }
}

impl Reservation {
    fn accepts_receipt(&self, receipt: &LiveChestReceipt) -> bool {
        receipt.uuid == self.prepared.request.uuid
            && receipt.pos == self.prepared.request.pos
            && receipt.adoption.pos() == self.prepared.request.pos
            && receipt.player_before == self.transfer.player_before
            && receipt.player_after == self.transfer.player_after
            && receipt.chest_after == self.transfer.chest_after
    }
}

impl Game {
    pub(super) fn begin_live_chest(
        &mut self,
        player: PlayerId,
        click: ContainerClick,
        state_id: i32,
        pos: BlockPos,
    ) {
        let Some(&(dimension, region_id)) = self.index.get(&player) else {
            return;
        };
        let Some(world) = self.worlds[dimension as usize].as_ref() else {
            return;
        };
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        let Some(region) = world.regions.get(region_id) else {
            return;
        };
        let Some(index) = region.player_index(player) else {
            return;
        };
        let Some(prepared) = region.prepare_retained_shift_request(&ctx, index, &click) else {
            tracing::debug!("captured retained chest window failed coordinator revalidation");
            self.close_stale_chest_window(dimension, region_id, player, click.window);
            return;
        };

        if prepared.state_id != state_id || prepared.request.pos != pos {
            tracing::debug!("retained chest window changed before reservation");
            self.close_stale_chest_window(dimension, region_id, player, click.window);
            return;
        }
        let player_available = self.player_io.as_ref().is_some_and(|io| {
            io.can_checkpoint(prepared.request.uuid) && io.participant_is_drained(prepared.request.uuid)
        });
        if !self.config.experimental_retained_chest_transfer
            || self.config.multiworld
            || self.manual_checkpoint.is_some()
            || self.live_chest.reservation.is_some()
            || world.storage.is_none()
            || !player_available
        {
            tracing::debug!(
                manual_checkpoint = self.manual_checkpoint.is_some(),
                other_reservation = self.live_chest.reservation.is_some(),
                storage_available = world.storage.is_some(),
                player_available,
                "retained chest reservation not admitted"
            );
            self.reject_live_chest(dimension, region_id, player, &prepared);
            return;
        }
        let Some(checkpoint) = region.chunks.retained_chest_checkpoint(pos) else {
            tracing::debug!("retained chest has no clean inline checkpoint");
            self.reject_live_chest(dimension, region_id, player, &prepared);
            return;
        };
        let Some(transfer) = prepare_transfer(
            &prepared.request.expected_player,
            &prepared.request.expected_chest,
            prepared.request.source,
        ) else {
            self.reject_live_chest(dimension, region_id, player, &prepared);
            return;
        };
        let Some(record) = self.player_records.get_mut(&player) else {
            self.reject_live_chest(dimension, region_id, player, &prepared);
            return;
        };
        // Reuse ordinary snapshot semantics (position, vitals, components) and await
        // its acknowledgement in the player lane before the world worker can write.
        match record.data.checkpoint(&region.players[index], dimension.key()) {
            Ok(Some(snapshot)) => self
                .player_io
                .as_mut()
                .expect("checked player IO")
                .queue_save(snapshot),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "retained chest participant checkpoint rejected");
                self.reject_live_chest(dimension, region_id, player, &prepared);
                return;
            }
        }
        tracing::debug!("retained chest reservation admitted");
        self.live_chest.reservation = Some(Reservation {
            player,
            dimension,
            region: region_id,
            prepared,
            transfer,
            stage: Stage::Drain(Box::new(checkpoint)),
            deadline: self.tick.saturating_add(RESERVATION_TICKS),
        });
        // Start player checkpoint admission or submit already-drained work in this
        // same global phase. The normal advancement still polls only bounded
        // queues and contains all deadline, drain and recovery checks.
        self.advance_live_chest();
    }

    fn close_stale_chest_window(
        &mut self,
        dimension: Dimension,
        region_id: RegionId,
        player: PlayerId,
        window: i32,
    ) {
        let Some(world) = self.worlds[dimension as usize].as_mut() else {
            return;
        };
        let Some(region) = world.regions.get_mut(region_id) else {
            return;
        };
        let Some(index) = region.player_index(player) else {
            return;
        };
        region.close_stale_retained_shift(index, window);
        region.players[index].conn.flush();
    }

    fn reject_live_chest(
        &mut self,
        dimension: Dimension,
        region_id: RegionId,
        player: PlayerId,
        prepared: &PreparedRetainedShift,
    ) {
        let Some(world) = self.worlds[dimension as usize].as_mut() else {
            return;
        };
        let Some(region) = world.regions.get_mut(region_id) else {
            return;
        };
        let Some(index) = region.player_index(player) else {
            return;
        };
        region.finish_retained_chest_shift(index, prepared, false);
        region.players[index].conn.flush();
    }

    fn poison_live_chest(&mut self, error: io::Error) {
        tracing::error!(%error, "retained chest transfer could not be reconciled; stopping without new snapshots");
        self.live_chest.poisoned = true;
        self.storage_error = Some(error);
        self.stopping = true;
    }

    pub(super) fn advance_live_chest(&mut self) {
        let mut held = self
            .live_chest
            .reservation
            .take()
            .expect("active chest reservation");
        let result = self.advance_reserved_chest(&mut held);
        match result {
            Ok(true) => {}
            Ok(false) => self.live_chest.reservation = Some(held),
            Err(error) => self.poison_live_chest(error),
        }
    }

    /// True ends the fence; false retains it across the next tick.
    fn advance_reserved_chest(&mut self, held: &mut Reservation) -> io::Result<bool> {
        let player_drained = if matches!(held.stage, Stage::Drain(_)) {
            let io = self
                .player_io
                .as_mut()
                .ok_or_else(|| io::Error::other("missing player storage"))?;
            self.live_chest.ready.extend(io.advance()?);
            io.participant_is_drained(held.prepared.request.uuid)
        } else {
            // The player lane must not admit writes while the world worker
            // owns this participant. Leave even unrelated admission paused.
            false
        };
        let world = self.worlds[held.dimension as usize]
            .as_mut()
            .ok_or_else(|| io::Error::other("missing chest world"))?;
        let (chunks, _) = world
            .storage
            .as_mut()
            .ok_or_else(|| io::Error::other("missing chest storage"))?;
        chunks.poll_completions(&mut world.regions, &world.info, self.tick)?;

        if let Stage::Submitted(ticket) = held.stage {
            if let Some(done) = chunks.take_chest_completion() {
                if done.ticket != ticket {
                    return Err(io::Error::other("unexpected chest completion ticket"));
                }
                return match done.result {
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt))) => {
                        self.adopt_live_chest(held, ticket, &receipt)?;
                        Ok(true)
                    }
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::RejectedNoJournal(reason))) => {
                        tracing::debug!(?reason, "retained chest request rejected before publication");
                        self.reject_live_chest(held.dimension, held.region, held.player, &held.prepared);
                        Ok(true)
                    }
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::NeedsRecovery(reason))) => Err(
                        io::Error::other(format!("chest disk recovery required: {reason:?}")),
                    ),
                    _ => Err(io::Error::other("unexpected chest disk completion")),
                };
            }
        }

        match reservation_limit(
            self.tick,
            held.deadline,
            self.events.len(),
            matches!(held.stage, Stage::Submitted(_)),
        ) {
            ReservationLimit::Continue => {}
            ReservationLimit::CancelBeforeWrite => {
                self.reject_live_chest(held.dimension, held.region, held.player, &held.prepared);
                return Ok(true);
            }
            ReservationLimit::UnconfirmedWrite => {
                return Err(io::Error::other(
                    "retained chest completion not confirmed within reservation bound",
                ));
            }
        }

        if let Stage::Drain(ref checkpoint) = held.stage {
            if chunks.is_drained() && player_drained {
                let expected = &held.prepared.request;
                let work = LiveChestWork {
                    request: FencedChestRequest {
                        pos: expected.pos,
                        uuid: expected.uuid,
                        source: expected.source,
                        default_biome: expected.default_biome,
                        expected_player: expected.expected_player,
                        expected_chest: expected.expected_chest,
                    },
                    checkpoint: (**checkpoint).clone(),
                };
                match chunks.try_submit_live_chest_transfer(Box::new(work)) {
                    Ok(ticket) => {
                        tracing::debug!(ticket, "retained chest disk work admitted");
                        held.stage = Stage::Submitted(ticket);
                    }
                    Err(error) if error.why == SubmitFailure::Busy => {}
                    Err(_) => return Err(io::Error::other("retained chest disk worker unavailable")),
                }
            }
        }
        Ok(false)
    }

    fn adopt_live_chest(
        &mut self,
        held: &Reservation,
        ticket: Ticket,
        receipt: &LiveChestReceipt,
    ) -> io::Result<()> {
        let error = || io::Error::other("durable retained chest receipt did not match fenced live state");
        if !held.accepts_receipt(receipt)
            || self.index.get(&held.player) != Some(&(held.dimension, held.region))
        {
            return Err(error());
        }
        let WorldRuntime {
            regions,
            storage,
            info,
            ..
        } = self.worlds[held.dimension as usize].as_mut().ok_or_else(error)?;
        let region = regions.get_mut(held.region).ok_or_else(error)?;
        let index = region.player_index(held.player).ok_or_else(error)?;
        let record = self.player_records.get_mut(&held.player).ok_or_else(error)?;
        let (chunks, _) = storage.as_mut().ok_or_else(error)?;
        let player = &mut region.players[index];
        if player.profile.uuid != receipt.uuid
            || player.inventory.has_unsent_changes()
            || player.inventory.prepared_chest_snapshot() != Some(receipt.player_before)
            || !region
                .chunks
                .apply_retained_chest_adoption(receipt.pos, &receipt.adoption)
            || !player
                .inventory
                .apply_prepared_chest_inventory(&receipt.player_before, &receipt.player_after)
        {
            return Err(error());
        }
        // The authoritative full chest window below covers exactly these newly made
        // main-inventory edits. Do not send a duplicate snapshot/state on the next tick.
        let _ = player.inventory.take_changes();
        record.data.mark_checkpoint_dirty();
        // Network close can precede its deferred game event. The actor is still
        // indexed and adopted above; a dead connection does not need a packet ACK.
        if !chunks.acknowledge_chest_adoption(ticket, true)
            || (!region.finish_retained_chest_shift(index, &held.prepared, true)
                && !region.players[index].conn.is_closed())
        {
            return Err(error());
        }
        let ctx = Shared {
            config: &self.config,
            world: info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        region.refresh_retained_chest_views(
            &ctx,
            receipt.pos,
            &held.transfer.chest_before,
            &receipt.chest_after,
        );
        for p in &mut region.players {
            p.conn.flush();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_pause_never_retries_an_admitted_write() {
        for (tick, events) in [(20, 0), (19, MAX_WAITING_EVENTS), (20, MAX_WAITING_EVENTS)] {
            assert_eq!(
                reservation_limit(tick, 20, events, false),
                ReservationLimit::CancelBeforeWrite
            );
            assert_eq!(
                reservation_limit(tick, 20, events, true),
                ReservationLimit::UnconfirmedWrite
            );
        }
        for submitted in [true, false] {
            assert_eq!(
                reservation_limit(19, 20, MAX_WAITING_EVENTS - 1, submitted),
                ReservationLimit::Continue
            );
        }
    }
}
