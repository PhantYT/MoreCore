//! Terminal unwind boundary for the region phase, not for coordinator tasks.
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};

use morecore_types::Dimension;
use rayon::prelude::*;

use super::regions::RegionId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RegionTickFault {
    pub(super) tick: u64,
    pub(super) dimension: Dimension,
    pub(super) region: RegionId,
}

#[derive(Debug)]
pub(super) struct RegionTickFailure(pub(super) Vec<RegionTickFault>);

impl fmt::Display for RegionTickFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "terminal region tick failure: {:?}", self.0)
    }
}

impl std::error::Error for RegionTickFailure {}

/// Enumerate before filtering holes to report the actual stable region IDs.
/// All tasks join before returning. A caller seeing any fault must not resume
/// the pass, send normal player-logout saves, or publish new world snapshots.
pub(super) fn tick_regions<T: Send>(
    slots: &mut [Option<T>],
    dimension: Dimension,
    tick: u64,
    parallel: bool,
    run: impl Fn(&mut T) + Sync,
) -> Vec<RegionTickFault> {
    let capture = |(index, slot): (usize, &mut Option<T>)| {
        let slot = slot.as_mut()?;
        catch_unwind(AssertUnwindSafe(|| run(slot))).err().map(|payload| {
            // Terminal path: do not run an arbitrary panic payload destructor.
            std::mem::forget(payload);
            RegionTickFault {
                tick,
                dimension,
                region: index as RegionId,
            }
        })
    };
    if parallel {
        slots.par_iter_mut().enumerate().filter_map(capture).collect()
    } else {
        slots.iter_mut().enumerate().filter_map(capture).collect()
    }
}
