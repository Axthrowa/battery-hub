"""judge_charge from src-tauri/src/charge.rs, for scripts that run without the app.

The thresholds are not copied here: they are read from
src-tauri/charge-rules.json, the same file build.rs compiles into the app. The
logic is a transcription, held to the Rust code by the shared scenarios in
src-tauri/charge-cases.json, which both test suites run
(scripts/test_charge_rules.py here, shared_charge_cases_hold in Rust).

A charging flag on its own is worth very little: a receiver keeps serving the
last frame it heard from a device that has gone off the air, so it will claim
the cable for hours after the mouse is back on the desk. The level is the
evidence. A charge that is happening gains points; one that is losing them is
not happening at all.
"""
import json
import os

_RULES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src-tauri", "charge-rules.json")

with open(_RULES, encoding="utf-8") as _f:
    _rules = json.load(_f)

FULL_ENOUGH = _rules["fullEnough"]["value"]
FULL_STALL_MS = _rules["fullStallMs"]["value"]
CHARGE_GRACE_MS = _rules["chargeGraceMs"]["value"]
CHARGE_STALL_MS = _rules["chargeStallMs"]["value"]
CHARGE_DROP_TOLERANCE = _rules["chargeDropTolerance"]["value"]

FILLING, FULL, DISBELIEVED = "charging", "full", "not charging"


class Watch:
    def __init__(self, percent, now):
        self.peak = percent
        self.since = now
        self.climbed = False
        self.stale = False


def judge_charge(watch, percent, now, wired=False):
    """`wired` is a reading taken over the cable itself, which is not a
    receiver repeating an old frame: standing still is no reason to doubt it."""
    if percent > watch.peak:
        # It gained: the flag belongs to a charge that is really under way.
        watch.peak, watch.since = percent, now
        watch.climbed, watch.stale = True, False
    elif watch.peak - percent >= CHARGE_DROP_TOLERANCE:
        # It lost charge while claiming the cable, which nothing on a charger
        # does. The peak follows the level down so a charge starting later
        # reads as a gain on the very next poll.
        watch.peak, watch.since, watch.stale = percent, now, True

    waited = max(0, now - watch.since)
    near_done = watch.climbed and percent >= FULL_ENOUGH
    patience = CHARGE_STALL_MS if watch.climbed else CHARGE_GRACE_MS
    if not near_done and not wired and waited >= patience:
        watch.stale = True

    if percent >= 100:
        return FULL
    if watch.stale:
        return DISBELIEVED
    if near_done and waited >= FULL_STALL_MS:
        return FULL
    return FILLING
