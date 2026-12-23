"""Propose device-location catalog entries from shared learned devices.

    python scripts/build_locations.py SHARED_DIR [SHARED_DIR ...] [--min 3] [--write]

SHARED_DIR holds the `battery-hub-learned-device-*.json` files the report
relay attached in Discord. A location (VID:PID:usage page:report ID:byte
offset) is proposed only when at least `--min` different senders shared it
and at least 3 in 4 of the senders for that VID:PID agree on it. The sender
tag is set by the relay, never by the app (see report-relay/worker.js), so
one person sharing the same device again is still one record.

Without --write it only prints what it would add and why. With --write it
adds the entries to catalog/device-locations.json and raises `version` by
one. The release workflow signs that file; nothing here signs anything.
Read the printed review before releasing: the rules filter, they do not
prove a byte is a battery.
"""
import argparse
import json
import os
import re
import sys
import unicodedata
from collections import Counter, defaultdict

CATALOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "catalog", "device-locations.json")
FORMAT = "battery-hub-device-locations"
KIND = "battery-hub-learned-device"
AGREEMENT = 0.75
# The app drops a catalog entry outside these (LearnedDevice::validate in
# learned.rs) or on a standard usage page, so none is proposed.
VENDOR_PAGE = 0xFF00
MAX_OFFSET = 15
MAX_PERCENT = 100
HEX4 = re.compile(r"^[0-9a-f]{4}$")
SENDER = re.compile(r"^[0-9a-f]{12}$")
DEVICE_FIELDS = {"name", "vendorId", "productId", "usagePage", "usage", "interface", "reportId", "byteOffset", "maxValue"}


def _int(value, low, high):
    return isinstance(value, int) and not isinstance(value, bool) and low <= value <= high


def invalid(record):
    """Why a shared file is not a usable record, or None. Mirrors the app's ranges, as the relay does."""
    if not isinstance(record, dict) or record.get("kind") != KIND or record.get("format") != 1:
        return "not a learned device"
    if not isinstance(record.get("sender"), str) or not SENDER.match(record["sender"]):
        return "no sender tag (relay without SENDER_SALT)"
    d = record.get("device")
    if not isinstance(d, dict) or set(d) - DEVICE_FIELDS:
        return "unexpected device fields"
    name = d["name"].strip() if isinstance(d.get("name"), str) else ""
    # Cs is half an emoji, which cannot be written to the catalog file.
    if not 1 <= len(name) <= 120 or any(unicodedata.category(c) in ("Cc", "Cs") for c in name):
        return "bad name"
    if not all(isinstance(d.get(k), str) and HEX4.match(d[k]) for k in ("vendorId", "productId", "usagePage")):
        return "bad ids"
    if d.get("usage") is not None and not (isinstance(d["usage"], str) and HEX4.match(d["usage"])):
        return "bad usage"
    if d.get("interface") is not None and not _int(d["interface"], -1, 64):
        return "bad interface"
    if not (_int(d.get("reportId"), 0, 255) and _int(d.get("byteOffset"), 0, MAX_OFFSET) and _int(d.get("maxValue"), 0, MAX_PERCENT)):
        return "bad location"
    return None


def location(d):
    return (int(d["vendorId"], 16), int(d["productId"], 16), int(d["usagePage"], 16), d["reportId"], d["byteOffset"])


def label(key):
    vid, pid, page, report, offset = key
    return f"{vid:04x}:{pid:04x} page {page:04x} report {report} byte {offset}"


def read_records(dirs):
    """Valid records and (path, reason) for the files that were skipped."""
    records, skipped = [], []
    for top in dirs:
        for root, _, files in os.walk(top):
            for name in sorted(files):
                if not name.endswith(".json"):
                    continue
                path = os.path.join(root, name)
                try:
                    with open(path, encoding="utf-8") as f:
                        record = json.load(f)
                except (OSError, ValueError) as error:
                    skipped.append((path, f"unreadable: {error}"))
                    continue
                reason = invalid(record)
                if reason:
                    skipped.append((path, reason))
                else:
                    records.append(record)
    return records, skipped


def common(values):
    return Counter(values).most_common(1)[0][0]


def propose(records, catalog_devices, minimum):
    """(entries to add, review lines). Catalog devices use the catalog's own shape."""
    by_key = defaultdict(list)
    senders_by_product = defaultdict(set)
    for record in records:
        key = location(record["device"])
        if key[2] < VENDOR_PAGE:
            continue  # the app drops it, so it must not count toward agreement either
        by_key[key].append(record)
        senders_by_product[key[:2]].add(record["sender"])

    in_catalog = {
        (d["vendorId"], d["productId"], d["usagePage"], d["reportId"], d["byteOffset"]) for d in catalog_devices
    }
    catalog_products = {key[:2] for key in in_catalog}
    entries, review = [], []
    for key in sorted(by_key):
        group = by_key[key]
        senders = {r["sender"] for r in group}
        everyone = senders_by_product[key[:2]]
        share = len(senders) / len(everyone)
        line = f"{label(key)}: {len(senders)} sender(s), {len(senders)}/{len(everyone)} agree"
        if key in in_catalog:
            review.append(f"already in catalog  {line}")
            continue
        if key[:2] in catalog_products:
            review.append(f"SKIP other location in catalog  {line}")
            continue
        if len(senders) < minimum:
            review.append(f"wait  {line} (needs {minimum})")
            continue
        if share < AGREEMENT:
            review.append(f"SKIP disputed  {line}")
            continue
        devices = [r["device"] for r in group]
        maxima = Counter(d["maxValue"] for d in devices)
        usage = common(d.get("usage") for d in devices)
        entry = {
            "name": common(d["name"].strip() for d in devices),
            "vendorId": key[0],
            "productId": key[1],
            "usagePage": key[2],
            "usage": int(usage, 16) if usage else None,
            "interface": common(d.get("interface") for d in devices),
            "reportId": key[3],
            "byteOffset": key[4],
            "maxValue": maxima.most_common(1)[0][0],
        }
        entries.append(entry)
        note = f" (maximum disputed: {dict(maxima)})" if len(maxima) > 1 else ""
        names = sorted({d["name"].strip() for d in devices})
        review.append(f"ADD  {line}, as {entry['name']!r}{note}; names seen: {names}")
    return entries, review


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("dirs", nargs="+", help="folders of shared learned-device files")
    parser.add_argument("--min", type=int, default=3, help="different senders needed (default 3)")
    parser.add_argument("--catalog", default=CATALOG)
    parser.add_argument("--write", action="store_true", help="add the entries and raise the version")
    args = parser.parse_args(argv)
    if args.min < 2:
        parser.error("--min must be at least 2: one sender proves nothing")

    with open(args.catalog, encoding="utf-8") as f:
        catalog = json.load(f)
    if catalog.get("format") != FORMAT:
        sys.exit(f"{args.catalog} is not a device-location catalog")

    records, skipped = read_records(args.dirs)
    entries, review = propose(records, catalog["devices"], args.min)
    for path, reason in skipped:
        print(f"skipped {path}: {reason}")
    for line in review:
        print(line)
    print(f"{len(records)} record(s), {len(entries)} new entr{'y' if len(entries) == 1 else 'ies'}")

    if args.write and entries:
        catalog["devices"].extend(entries)
        catalog["version"] += 1
        with open(args.catalog, "w", encoding="utf-8", newline="\n") as f:
            json.dump(catalog, f, indent=2, ensure_ascii=False)
            f.write("\n")
        print(f"wrote {args.catalog}, version {catalog['version']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
