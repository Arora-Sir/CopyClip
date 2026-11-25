"""A stand-in for this PC's clipboard that lives in memory, used by `tray.py --no-clipboard`.

The black-box tier (tools/run_tests.py --blackbox) runs a second daemon beside the production one. That daemon must never read or write the real Windows clipboard, so its "laptop" node is this class. Writes are kept as the current clip, and `inject` plays a local copy into the hub the way WindowsNode does for a real one.
"""

from __future__ import annotations

import threading

from core.interfaces import ClipboardNode
from core.models import ClipPayload, WriteResult


class MemoryClipboardNode(ClipboardNode):
    def __init__(self, name: str = "laptop") -> None:
        super().__init__(name)
        self._lock = threading.Lock()
        self._current: ClipPayload | None = None
        self.writes: list[ClipPayload] = []

    def start(self) -> None:
        pass

    def stop(self) -> None:
        pass

    @property
    def available(self) -> bool:
        return True

    def write(self, payload: ClipPayload) -> str:
        with self._lock:
            self._current = payload
            self.writes.append(payload)
            del self.writes[:-50]
        return WriteResult.OK

    def read_text(self) -> str | None:
        with self._lock:
            current = self._current
        return current.text if current is not None else None

    def copy_text_to_clipboard(self, text: str) -> None:
        self.inject(ClipPayload.from_text(text, self.name))

    def inject(self, payload: ClipPayload) -> None:
        """A local copy: becomes the current clip and is routed like a real one."""
        with self._lock:
            self._current = payload
        self._emit(payload)
