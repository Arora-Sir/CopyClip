"""The shared vectors in tests/vectors/ must match what the Python code does today.

The Rust port replays the same files, so a Python change that alters behaviour shows up here first and forces the vectors (and the Rust side) to be updated in the same change.
"""

import os
import unittest

from tests import fakes  # noqa: F401  (sets sys.path)
from tools import gen_vectors


class VectorTests(unittest.TestCase):
    def test_every_vector_file_matches_the_python_oracle(self):
        for name in gen_vectors.GENERATORS:
            with self.subTest(name=name):
                path = os.path.join(gen_vectors.OUT_DIR, name)
                with open(path, encoding="utf-8") as fh:
                    self.assertEqual(fh.read(), gen_vectors.render(name),
                                     f"{name} is stale, run python tools/gen_vectors.py")


if __name__ == "__main__":
    unittest.main()
