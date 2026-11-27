import os
import subprocess
import tempfile
import unittest

from windows_app import fileacl


@unittest.skipUnless(os.name == "nt", "Windows ACLs")
class RestrictToCurrentUserTests(unittest.TestCase):
    def acl(self, path):
        return subprocess.run(["icacls", path], capture_output=True, text=True).stdout

    def test_only_the_user_and_system_remain(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "secret.json")
            open(path, "w").close()
            self.assertTrue(fileacl.restrict_to_current_user(path))
            acl = self.acl(path)
            self.assertIn(os.environ["USERNAME"], acl)
            self.assertIn("SYSTEM", acl)
            for broad in ("BUILTIN\\Users", "Authenticated Users", "Everyone", "(I)"):
                self.assertNotIn(broad, acl)
            with open(path, "w") as fh:
                fh.write("still writable by its owner")

    def test_missing_file_is_a_no_op(self):
        self.assertFalse(fileacl.restrict_to_current_user(os.path.join(tempfile.gettempdir(), "no-such-copyclip-file")))
