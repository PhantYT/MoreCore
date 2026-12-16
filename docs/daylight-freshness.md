# Daylight detector scheduling and freshness boundary (design only)

The detector is an experimental main-hand click sample. Its encoded block
power is a display state, not an always-fresh input to lamps or wire. A clock
change and later roof are not supposed to recalculate that state in the click
slice. This note does not add a queue, source, tick hook or consumer.

## Before scheduling

Obtain native 1.21.11 evidence for first tick and cadence alignment (loaded
block-entity tick versus global/section slot), clock freeze and command jumps,
activation/unload order, and neighbor updates. Existing timeline evidence
covers what values to sample, not the exact runtime tick phase that admits
them. Until tested, do not implement a guessed period or tick offset.

An initial scheduler should be volatile-only, Overworld-only, clear-sky-only
and opt-in even when detector clicks are enabled. Index only admitted loaded
detectors, not every world position. Each work entry would carry world and
dimension, owned region/section incarnation, holder generation, position, exact
detector mode and schedule generation. A work item must not load a missing
chunk, move across an owner implicitly, or outlive unload/replace. Bound queue
capacity, per-region examination and due work per tick, with fair resumption;
for overload explicitly hold/refuse an experimental transition instead of
quietly leaving an expired signal usable. Deferred work is not silently
rescheduled as a fresh sample.

## Before consumers

At a proposed source read, revalidate the exact current loaded detector and
current open-sky column under its owner, plus canonical time/phase and route.
If reading sampled state rather than deriving fresh output, require a trusted
runtime receipt with same detector mode, source/holder generation, time epoch
(including direct set jumps), world and column revision. Recheck both endpoints
before applying any block transaction. A positive previously published value
must be explicitly invalidated on roof, removal, mode change, weather opt-in,
clock jump, or owner loss; simply dropping an old queued update can leave a
dependent lamp lit. Prove falling-edge behavior and asymmetric neighbor effects
in an isolated native fixture before admitting lamp or dust consumers. A
persistent or restored display power is not evidence that such a receipt exists.
