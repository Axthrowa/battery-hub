"""python -m unittest discover -s scripts -p "test_*.py"

Runs src-tauri/charge-cases.json against the Python judge_charge. The Rust
test shared_charge_cases_hold runs the same file, so both answer every
scenario the same way or one suite fails.
"""
import json
import os
import unittest

import charge_rules as rules

_CASES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src-tauri", "charge-cases.json")
_EXPECT = {"filling": rules.FILLING, "full": rules.FULL, "disbelieved": rules.DISBELIEVED}


class SharedChargeCases(unittest.TestCase):
    def test_every_case_matches(self):
        with open(_CASES, encoding="utf-8") as f:
            cases = json.load(f)["cases"]
        self.assertGreaterEqual(len(cases), 10)
        for case in cases:
            watch = rules.Watch(case["start"], 0)
            for poll in case["polls"]:
                with self.subTest(case=case["name"], at=poll["atMs"]):
                    got = rules.judge_charge(watch, poll["percent"], poll["atMs"], poll.get("wired", False))
                    self.assertEqual(got, _EXPECT[poll["expect"]])

    def test_thresholds_come_from_the_shared_file(self):
        self.assertEqual(rules.FULL_ENOUGH, 95)
        self.assertEqual(rules.CHARGE_GRACE_MS, 3 * 60 * 1000)


if __name__ == "__main__":
    unittest.main()
