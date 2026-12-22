"""python -m unittest discover -s scripts -p "test_*.py"

The rules that decide which shared learned devices become catalog entries.
"""
import json
import os
import tempfile
import unittest

import build_locations as bl


def shared(sender, byte=3, max_value=100, pid="fa09", name="Aula F99", page="ff02"):
    return {
        "kind": "battery-hub-learned-device",
        "format": 1,
        "appVersion": "0.5.0",
        "sender": sender,
        "device": {
            "name": name,
            "vendorId": "3554",
            "productId": pid,
            "usagePage": page,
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

    def test_only_vendor_pages_are_proposed(self):
        entries, review = bl.propose([shared(tag(i), page="0001") for i in range(3)], [], 3)
        self.assertEqual(entries, [])
        self.assertEqual(review, [])
        self.assertEqual(len(bl.propose([shared(tag(i), page="ff02") for i in range(3)], [], 3)[0]), 1)

    def test_a_standard_page_record_does_not_count_as_a_sender(self):
        records = [shared(tag(i)) for i in range(3)] + [shared(tag(i), page="0001") for i in range(3, 5)]
        entries, review = bl.propose(records, [], 3)
        self.assertEqual(len(entries), 1, "3 of 3 senders on vendor pages agree")
        self.assertFalse(any("disputed" in line for line in review))

    def test_a_name_the_app_would_refuse_is_not_proposed(self):
        for name in ["Aula\nF99", "Aula\x00F99", "Aula\x85F99", "Aula\ud83d", "   ", "x" * 121, "\U0001f3a7" * 121]:
            record = shared(tag(0), name=name)
            self.assertIsNotNone(bl.invalid(record), repr(name))
        for name in ["Aula F99 \u00e9", "x" * 120, "\U0001f3a7" * 120, " " + "x" * 120 + " "]:
            self.assertIsNone(bl.invalid(shared(tag(0), name=name)), repr(name))

    def test_nothing_is_proposed_that_the_app_would_drop(self):
        for change in ({"byteOffset": 16}, {"maxValue": 101}, {"interface": 65}):
            record = shared(tag(0))
            record["device"].update(change)
            self.assertIsNotNone(bl.invalid(record), change)
        for change in ({"byteOffset": 15}, {"maxValue": 100}, {"interface": 64}, {"interface": -1}):
            record = shared(tag(0))
            record["device"].update(change)
            self.assertIsNone(bl.invalid(record), change)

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
