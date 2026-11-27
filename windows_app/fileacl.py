"""Limit a secret file (the API token file, the mesh key) to the signed-in Windows user and SYSTEM.

Files under the repo folder inherit the drive's ACL, which on a D: drive usually grants every local account read access.
"""
from __future__ import annotations

import logging
import os
import subprocess

log = logging.getLogger("copyclip.acl")

_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
_SYSTEM_SID = "*S-1-5-18"


def current_user() -> str:
    """DOMAIN\\name of the signed-in user, the form icacls accepts."""
    domain = os.environ.get("USERDOMAIN", "")
    name = os.environ.get("USERNAME", "")
    return f"{domain}\\{name}" if domain else name


def write_private(path: str, text: str) -> None:
    """Write `text` so that only the current user and SYSTEM can ever read it, and readers never see a partial file.
    NOTE: The temp file is locked down while still empty, filled, then renamed over `path`.
    NOTE: A rename on the same volume keeps the temp file's own (non-inherited) ACL, which tests/unit/test_fileacl.py checks.
    """
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8"):
        pass
    restrict_to_current_user(tmp)
    with open(tmp, "w", encoding="utf-8") as fh:
        fh.write(text)
    os.replace(tmp, path)


def restrict_to_current_user(path: str) -> bool:
    """Drop inherited entries and grant full control to the current user and SYSTEM only. Returns False when icacls fails."""
    if os.name != "nt" or not os.path.exists(path):
        return False
    cmd = ["icacls", path, "/inheritance:r", "/grant:r", f"{current_user()}:(F)", f"{_SYSTEM_SID}:(F)"]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=15, creationflags=_NO_WINDOW)
    except (OSError, subprocess.TimeoutExpired):
        log.exception("could not restrict access to %s", path)
        return False
    if r.returncode != 0:
        log.warning("could not restrict access to %s: %s", path, (r.stdout + r.stderr).strip()[:200])
        return False
    return True
