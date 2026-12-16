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

## Owned lamp read, not a lamp transition

The read-only candidate combines the ordinary known lamp inputs and the direct
certified detector display. Only the four horizontal receivers and the one
below the detector are admitted; the lamp above is outside the open-sky
route. The lamp and positive detector must be in the same loaded, sent
holder. Unknown detector observations don't override a known positive in
either lane and cannot establish known zero. There is no dust source or
change to normal lamp behavior.

Do not reuse the existing lamp-off queue unchanged. It drains before inbox
and before periodic sampling, removes an entry before reevaluating it, and
its lamp release checks ordinary inputs only. Generic neighbor refresh can
also enqueue an ordinary off after a detector edit and before that detector
has published a new certificate. Observer-held lamps have separate lease
ownership; a daylight read does not transfer it. Before adding mutations,
bind each daylight transition and timer to its source, holder and exact
receiver state (including replacements), evaluate source refresh/cancel
before deciding a due release, keep unknown separate from known zero, and
retire the release debt explicitly if that evidence cannot be reacquired.
The four-tick native duration is world age. The outer tick advances before
work that can return early (such as live chest reservation); use the world
clock or prove scope excludes every divergence rather than borrowing that
counter by assumption.

## Owned rehearsal of the release debt

The isolated test queue is bounded and retains one exact enrolled release
obligation per lamp. Its clock is world age. The owner must first establish a
positive with exact lamp holder/incarnation, expected state, and
source/incarnation/route generation. A first confirmed zero after periodic
sampling arms age + 4; repeated zero cannot move that deadline. Returning
power, or a gap in trusted evidence after the sampling phase, breaks the
obligation. Renewed confirmed zero then restarts the full four ages rather
than crediting time spent with an unobserved route. Evidence before periodic
sampling cannot arm, release, extend or cancel an obligation. Deletion or
route changes retire the exact old enrollment; no mismatched callback can
cancel or discharge a new one. An exact unchanged binding emits only one
decision and must be explicitly retired; the emitted decision is not a
world mutation.

The rehearsal is not wired. Exact per-cell incarnation is a prerequisite
that must come from the write owner: holder plus encoded state is not
sufficient to identify a lamp replaced with the same state. The evidence
phase selector in the owned test does not certify real scheduler ordering.

## Owned lamp-cell incarnation witness

A test-only cell watch now obtains holder, state and mutation invalidation
from the actual chunk owner. It watches only explicitly enrolled lamps in
loaded, sent holders without a disk revision. Watches move and die with
their holder, have a separate bounded budget, and retire on any successful
exact-cell write before re-enrollment can mint a new opaque incarnation.
Unrelated cells don't affect the identity. Neither this fixture nor the
release rehearsal has a live enrollment path; lighting, inventory and
normal lamp behavior are unchanged. A future coordinator still needs to
bind identities to its actual source receipts and ordered writes.

## Owned lamp identity bound to a post-sample decision

The combined owned fixture calls the real periodic detector sampler and
the real load/holder-aware observation before asking the world-age debt.
It crosses the native 13669→13670 transition; at the boundary, a read
before periodic still has no sample. After certification two lit neighbors
observe zero. Replacing just one with identical block bytes before the
deadline vetoes that debt; the untouched lamp yields one decision and is
not modified. No other timer reads this result.

Only the receiver is authenticated here. The test owns a fixed source route
and assumes its source incarnation. An actual consumer still needs an
explicit default-off gate, a trusted per-route source incarnation that
survives only its own accepted power refresh, and ordered end-to-end
arbitration with the ordinary/observer lamp paths. In particular, do not
make any captured certificate live across unmatched edits, a clock reset,
or a roof ABA merely because the detector reads the same block again.
