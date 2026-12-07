"""python -m unittest discover -s scripts -p "test_*.py"

The rules that decide which shared learned devices become catalog entries.
"""
import json
import os
import tempfile
import unittest

import build_locations as bl


def shared(sender, byte=3, max_value=100, pid="fa09", name="Aula F99"):
    return {
        "kind": "battery-hub-learned-device",
        "format": 1,
        "appVersion": "0.5.0",
        "sender": sender,
        "device": {
            "name": name,
            "vendorId": "3554",
            "productId": pid,
            "usagePage": "ff02",
            "usage": None,
            "interface": 2,
            "reportId": 19,
            "byteOffset": byte,
            "maxValue": max_value,
        },
    }


def tag(n):
    return f"{n:012x}"


class Proposals(unittest.TestCase):
    def test_three_senders_who_agree_make_an_entry(self):
        entries, _ = bl.propose([shared(tag(i)) for i in range(3)], [], 3)
        self.assertEqual(len(entries), 1)
        entry = entries[0]
        self.assertEqual((entry["vendorId"], entry["productId"], entry["usagePage"]), (0x3554, 0xFA09, 0xFF02))
        self.assertEqual((entry["reportId"], entry["byteOffset"], entry["maxValue"]), (19, 3, 100))
        self.assertIsNone(entry["usage"])

    def test_one_sender_three_times_is_one_record(self):
        entries, review = bl.propose([shared(tag(1)) for _ in range(3)], [], 3)
        self.assertEqual(entries, [])
        self.assertIn("wait", review[0])

    def test_a_disputed_location_waits_for_a_person(self):
        records = [shared(tag(i)) for i in range(3)] + [shared(tag(i), byte=5) for i in range(3, 5)]
        entries, review = bl.propose(records, [], 3)
        self.assertEqual(entries, [], "3 of 5 senders is not enough agreement")
        self.assertTrue(any("disputed" in line for line in review))

    def test_a_product_already_in_the_catalog_is_not_changed(self):
        catalog = [{"name": "x", "vendorId": 0x3554, "productId": 0xFA09, "usagePage": 0xFF02,
                    "reportId": 19, "byteOffset": 7, "maxValue": 100}]
        entries, review = bl.propose([shared(tag(i)) for i in range(4)], catalog, 3)
        self.assertEqual(entries, [])
        self.assertIn("other location in catalog", review[0])

    def test_a_disputed_maximum_takes_the_common_one_and_says_so(self):
        records = [shared(tag(0), max_value=100), shared(tag(1), max_value=100), shared(tag(2), max_value=255)]
        entries, review = bl.propose(records, [], 3)
        self.assertEqual(entries[0]["maxValue"], 100)
        self.assertIn("maximum disputed", review[-1])

    def test_records_without_a_relay_tag_or_with_extra_fields_are_skipped(self):
        no_tag = shared(tag(0))
        del no_tag["sender"]
        extra = shared(tag(1))
        extra["device"]["serial"] = "ABC"
        client_tag = shared("me")
        for record in (no_tag, extra, client_tag):
            self.assertIsNotNone(bl.invalid(record))
        self.assertIsNone(bl.invalid(shared(tag(2))))

    def test_write_adds_entries_and_raises_the_version(self):
        with tempfile.TemporaryDirectory() as folder:
            records = os.path.join(folder, "shared")
            os.mkdir(records)
            for i in range(3):
                with open(os.path.join(records, f"r{i}.json"), "w", encoding="utf-8") as f:
                    json.dump(shared(tag(i)), f)
            with open(os.path.join(records, "broken.json"), "w", encoding="utf-8") as f:
                f.write("{")
            catalog = os.path.join(folder, "device-locations.json")
            with open(catalog, "w", encoding="utf-8") as f:
                json.dump({"format": bl.FORMAT, "version": 4, "devices": []}, f)

            bl.main([records, "--catalog", catalog])
            with open(catalog, encoding="utf-8") as f:
                self.assertEqual(json.load(f)["version"], 4, "no --write, no change")

            bl.main([records, "--catalog", catalog, "--write"])
            with open(catalog, encoding="utf-8") as f:
                written = json.load(f)
            self.assertEqual(written["version"], 5)
            self.assertEqual(len(written["devices"]), 1)

            bl.main([records, "--catalog", catalog, "--write"])
            with open(catalog, encoding="utf-8") as f:
                self.assertEqual(json.load(f)["version"], 5, "nothing new, no new version")


if __name__ == "__main__":
    unittest.main()
