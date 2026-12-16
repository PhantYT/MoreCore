# Daylight detector scheduling and freshness boundary

An experimental main-hand click can sample a detector immediately. The
separate default-off periodic mode admits only confirmed loaded placements
and clicks in the supported volatile, clear-sky Overworld. Native 1.21.11
evidence establishes the world-age modulo-20 phase. The bounded watch index
does not scan, pin or load terrain. Its encoded block power remains a
display state: no lamp or wire consumes it.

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

## Owned sample lifetime after periodic enrollment

A successfully published click or world-age periodic sample certifies exact
loaded detector display state for the remainder of its age/20 slot (with the
same explicit clock-command epoch). This is a sample-and-hold observation,
not extrapolation from current daytime. A natural daytime change never
recomputes the display or invalidates it inside that slot. Reads still check
current ownership, loaded/sent holder incarnation, exact display and strict
open sky. Detector edits, roof-column edits and explicit time commands
invalidate the old stamp, including replace/restore and clock ABA.

Global world age advances before region ticks. Inboxes (including clicks) and
chunk sending currently precede the periodic detector pass. At a boundary,
the previous slot is invalid **before** the inbox; a newly accepted click may
certify its own display, and periodic sampling can then recertify actual state.
No query can infer that an expired, unavailable or rejected stamp means
detector strength zero. Future release work straddling a boundary must not use
the old sample or commit a falling edge solely because an early region stage
cannot read it. At a minimum, release decisions that require the periodic
sample must consult it after the periodic pass with edit/ownership rechecks;
intermediate source transitions and pending timer cancellation need their
own ordered proof. No consumer or release hook is installed here.
