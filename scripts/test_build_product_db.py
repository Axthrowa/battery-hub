"""python -m unittest discover -s scripts -p "test_*.py"

A store that does not answer must not cost the brand its products.
"""
import contextlib
import importlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Pillow and NumPy are not installed for these tests: no picture is opened here,
# nor the reference ones the script looks at when it loads.
with mock.patch.dict(sys.modules, {name: mock.MagicMock() for name in ("numpy", "PIL")}), \
        mock.patch.object(Path, "glob", return_value=[]):
    db = importlib.import_module("build-product-db")


class KeepsWhatItHas(unittest.TestCase):
    def run_main(self, found):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            out = root / "public" / "products"
            (out / "acme").mkdir(parents=True)
            for name in ("old.webp", "unused.webp"):
                (out / "acme" / name).write_bytes(b"x")
            index = root / "public" / "product-images.json"
            index.write_text(json.dumps([{"brand": "acme", "name": "Old", "file": "/products/acme/old.webp"}]), encoding="utf-8")
            with mock.patch.multiple(db, ROOT=root, OUT_DIR=out, INDEX=index, build=lambda brand: found), \
                    mock.patch.object(db.sys, "argv", ["build-product-db.py", "acme"]), \
                    contextlib.redirect_stdout(io.StringIO()):
                db.main()
            names = [entry["name"] for entry in json.loads(index.read_text(encoding="utf-8"))]
            return names, sorted(path.name for path in (out / "acme").iterdir())

    def test_a_store_that_does_not_answer_changes_nothing(self):
        self.assertEqual(self.run_main([]), (["Old"], ["old.webp"]))

    def test_an_answer_replaces_the_brand(self):
        new = [{"brand": "acme", "name": "New", "image": "https://acme.example/new.jpg", "source": ""}]
        self.assertEqual(self.run_main(new), (["New"], []))


if __name__ == "__main__":
    unittest.main()
