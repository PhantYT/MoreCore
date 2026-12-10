//! Per-player chest window state. Imported contents are a read-only snapshot.

use morecore_protocol::packets::play::{ContainerClick, ItemStack};
use morecore_types::{BlockPos, ProtocolVersion};

use super::chest_fenced_job::FencedChestRequest;
use super::chest_prepare::TransferSource;
use super::inventory::{Inventory, OFFHAND};

pub(super) const CHEST_SLOTS: usize = 27;
const MAIN_START: usize = 9;
pub(super) const VIEW_SLOTS: usize = CHEST_SLOTS + (OFFHAND - MAIN_START);
const MAX_WINDOW_ID: u8 = 127;
const STATE_ID_MASK: i32 = 0x7fff;

pub(super) type ChestSnapshot = [Option<ItemStack>; CHEST_SLOTS];

/// Exact window coordinates retained by the coordinator until durable completion.
#[allow(dead_code)] // Not submitted by the live player path yet.
pub(super) struct PreparedRetainedShift {
    pub request: FencedChestRequest,
    pub window_id: u8,
    pub state_id: i32,
    pub legacy_action: Option<i16>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChestView {
    pub window_id: u8,
    pub pos: BlockPos,
    pub pair: Option<[BlockPos; 2]>,
    pub state_id: i32,
    pub retained: Option<Box<ChestSnapshot>>,
    pub rejected_legacy_action: Option<i16>,
}

impl ChestView {
    /// Window zero remains reserved for the player inventory; the legacy ID is a signed byte.
    pub fn new(window_id: u8, pos: BlockPos) -> Option<Self> {
        (1..=MAX_WINDOW_ID).contains(&window_id).then_some(Self {
            window_id,
            pos,
            pair: None,
            state_id: 1,
            retained: None,
            rejected_legacy_action: None,
        })
    }

    /// Confirm only a pure, exact Shift request for this retained single window;
    /// modern clients must present its state, legacy clients an action to ACK.
    pub(super) fn retained_shift_source(
        &self,
        version: ProtocolVersion,
        click: &ContainerClick,
    ) -> Option<TransferSource> {
        if self.retained.is_none()
            || self.pair.is_some()
            || self.rejected_legacy_action.is_some()
            || click.window != i32::from(self.window_id)
            || click.mode != 1
            || !matches!(click.button, 0 | 1)
        {
            return None;
        }
        let exact_wire = if version == ProtocolVersion::V1_16_5 {
            click.action.is_some() && click.state_id.is_none()
        } else {
            click.action.is_none() && click.state_id == Some(self.state_id)
        };
        if !exact_wire {
            return None;
        }
        match usize::try_from(click.slot).ok()? {
            slot if slot < CHEST_SLOTS => Some(TransferSource::Chest(slot)),
            slot if slot < VIEW_SLOTS => Some(TransferSource::Player(slot - CHEST_SLOTS)),
            _ => None,
        }
    }

    /// The next authoritative resync for this view, independent of window zero.
    pub fn advance_state(&mut self) -> i32 {
        self.state_id = self.state_id.wrapping_add(1) & STATE_ID_MASK;
        self.state_id
    }

    /// Remember the first unanswered legacy rejection, without replacing it on a repeat click.
    pub fn note_legacy_rejection(&mut self, action: i16) -> bool {
        if self.rejected_legacy_action.is_some() {
            return false;
        }
        self.rejected_legacy_action = Some(action);
        true
    }

    pub fn acknowledge_legacy(&mut self, window: i32, action: i16) -> bool {
        if window != i32::from(self.window_id) || self.rejected_legacy_action != Some(action) {
            return false;
        }
        self.rejected_legacy_action = None;
        true
    }
}

/// Cycle the 127 positive signed-byte window IDs. Zero is also the initial sentinel.
pub(super) fn next_window_id(previous: u8) -> u8 {
    if previous < MAX_WINDOW_ID { previous + 1 } else { 1 }
}

/// The chest's empty slots, followed by the player's main inventory and hotbar.
/// Window 0's crafting grid, armor, cursor and offhand do not belong to this view.
pub(super) fn view_slots(inventory: &Inventory) -> [Option<ItemStack>; VIEW_SLOTS] {
    let mut view = [None; VIEW_SLOTS];
    for (out, window_zero) in view[CHEST_SLOTS..].iter_mut().zip(MAIN_START..OFFHAND) {
        *out = inventory.get(window_zero);
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_ids_are_positive_and_state_is_local_and_wraps_fifteen_bits() {
        let pos = BlockPos::new(1, -2, 3);
        assert!(ChestView::new(0, pos).is_none());
        assert!(ChestView::new(128, pos).is_none());
        assert!(ChestView::new(u8::MAX, pos).is_none());
        for previous in 0..127 {
            assert_eq!(next_window_id(previous), previous + 1);
        }
        assert_eq!(next_window_id(127), 1);
        assert_eq!(next_window_id(128), 1);
        assert_eq!(next_window_id(u8::MAX), 1);

        let mut a = ChestView::new(1, pos).unwrap();
        let b = ChestView::new(127, pos).unwrap();
        assert_eq!(a.pos, pos);
        assert_eq!(a.advance_state(), 2);
        assert_eq!(b.state_id, 1);
        a.state_id = 0x7ffe;
        assert_eq!(a.advance_state(), 0x7fff);
        assert_eq!(a.advance_state(), 0);
        assert_eq!(a.advance_state(), 1);
    }

    #[test]
    fn snapshot_maps_only_main_and_hotbar_without_mutating_dirty_slots_or_cursor() {
        let mut inv = Inventory::default();
        for index in 1..=45 {
            inv.set(index, Some(ItemStack::new(index as u16, 1)));
        }
        let view = view_slots(&inv);
        assert_eq!(view.len(), 63);
        assert!(view[..27].iter().all(Option::is_none));
        for (i, id) in (9u16..=44).enumerate() {
            assert_eq!(view[27 + i], Some(ItemStack::new(id, 1)));
        }
        assert_eq!(inv.state_id(), 1);
        assert!(inv.cursor().is_none());
        assert_eq!(inv.take_changes().unwrap().slots.len(), 45);
    }

    #[test]
    fn cursor_is_not_a_view_slot_and_is_not_consumed() {
        let mut inv = Inventory::default();
        let item = morecore_data::item_by_name("dirt").unwrap();
        let stack = ItemStack::new(item, 3);
        assert!(inv.insert_plain(stack).is_none());
        assert!(inv.click_plain_left(36));
        assert_eq!(inv.cursor(), Some(stack));
        assert_eq!(view_slots(&inv), [None; VIEW_SLOTS]);
        assert_eq!(inv.cursor(), Some(stack));
    }

    #[test]
    fn retained_shift_requires_exact_modern_or_legacy_wire_shape() {
        let mut view = ChestView::new(7, BlockPos::new(0, 70, 0)).unwrap();
        let click = ContainerClick {
            window: 7,
            state_id: Some(view.state_id),
            slot: 26,
            button: 0,
            mode: 1,
            action: None,
        };
        let modern = ProtocolVersion::CANONICAL;
        assert_eq!(view.retained_shift_source(modern, &click), None);
        view.retained = Some(Box::new([None; CHEST_SLOTS]));
        assert_eq!(
            view.retained_shift_source(modern, &click),
            Some(TransferSource::Chest(26))
        );
        for (slot, expected) in [
            (27, Some(TransferSource::Player(0))),
            (62, Some(TransferSource::Player(35))),
            (63, None),
            (-1, None),
        ] {
            assert_eq!(
                view.retained_shift_source(modern, &ContainerClick { slot, ..click }),
                expected
            );
        }
        for click in [
            ContainerClick { window: 8, ..click },
            ContainerClick {
                state_id: None,
                ..click
            },
            ContainerClick {
                state_id: Some(0),
                ..click
            },
            ContainerClick {
                action: Some(1),
                ..click
            },
            ContainerClick { mode: 0, ..click },
            ContainerClick { button: 2, ..click },
        ] {
            assert_eq!(view.retained_shift_source(modern, &click), None);
        }
        let legacy = ProtocolVersion::V1_16_5;
        let old = ContainerClick {
            state_id: None,
            action: Some(i16::MIN),
            ..click
        };
        assert_eq!(
            view.retained_shift_source(legacy, &old),
            Some(TransferSource::Chest(26))
        );
        assert_eq!(view.retained_shift_source(legacy, &click), None);
        assert!(view.note_legacy_rejection(4));
        assert_eq!(view.retained_shift_source(legacy, &old), None);
        assert!(view.acknowledge_legacy(7, 4));
        view.pair = Some([view.pos, BlockPos::new(1, 70, 0)]);
        assert_eq!(view.retained_shift_source(modern, &click), None);
    }

    #[test]
    fn only_exact_legacy_ack_can_remove_the_current_window_rejection() {
        let mut view = ChestView::new(7, BlockPos::new(0, 0, 0)).unwrap();
        let action = i16::MIN;
        assert!(!view.acknowledge_legacy(7, action));
        assert!(view.note_legacy_rejection(action));
        assert!(!view.note_legacy_rejection(4));
        for (window, wrong) in [(0, action), (8, action), (7, 4), (263, action)] {
            assert!(!view.acknowledge_legacy(window, wrong));
        }
        assert_eq!(view.rejected_legacy_action, Some(action));
        assert!(view.acknowledge_legacy(7, action));
        assert!(!view.acknowledge_legacy(7, action));
        assert!(view.note_legacy_rejection(4));
        assert!(view.acknowledge_legacy(7, 4));
    }
}
