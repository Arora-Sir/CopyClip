"""Direct TCP stream from the PC to a device's ClipBridge stream server (BUG-026). 127.0.0.1 only.

The dialer (AndroidNode) must prove the key with AUTH and must make the server prove it with RESPONSE before any image byte is sent.
"""

import hashlib
import socket
import threading
import time
import unittest

from tests.fakes import FakeTransport
from core.models import ClipPayload, WriteResult
from nodes.android_node import AndroidNode
from transports import framing

KEY = b"k" * 32
DATA = bytes(range(256)) * 600  # 153,600 bytes, above the 131,072-byte direct-stream threshold


class FakeStreamServer:
    """One-connection stand-in for ClipBridge's inbound stream server.

    mode "honest" speaks the fixed handshake, "impostor" accepts any AUTH and answers the challenge without the key, "old" speaks the handshake from before BUG-026.
    """

    def __init__(self, mode):
        self.mode = mode
        self.after_handshake = b""
        self.frame = None
        self._srv = socket.socket()
        self._srv.bind(("127.0.0.1", 0))
        self._srv.listen(1)
        self.port = self._srv.getsockname()[1]
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self):
        conn, _ = self._srv.accept()
        conn.settimeout(5)
        f = conn.makefile("rwb", buffering=0)
        try:
            nonce = framing.new_nonce()
            f.write(f"HELLO {nonce}\n".encode())
            auth = f.readline().decode().strip()
            if self.mode == "honest" and auth != f"AUTH {framing.challenge_response(KEY, nonce)}":
                f.write(b"AUTH-FAIL\n")
                return
            f.write(b"AUTH-OK\n")
            if self.mode == "old":
                f.write(f"CHALLENGE {framing.new_nonce()}\n".encode())
            chall = f.readline().decode().strip()
            if self.mode != "old" and chall.startswith("CHALLENGE "):
                their = chall.split(" ", 1)[1]
                server_key = KEY if self.mode == "honest" else b"z" * 32
                f.write(f"RESPONSE {framing.challenge_response(server_key, their)}\n".encode())
            if self.mode != "honest":
                # Record anything the dialer sends after a failed proof. It must be nothing.
                conn.settimeout(1)
                try:
                    self.after_handshake = conn.recv(65536)
                except OSError:
                    pass
                return
            self.frame = f.readline().decode().strip()
            _, payload_line = framing.open_frame(KEY, self.frame, 0)
            total = int(payload_line.split(" ")[5])
            got = b""
            while len(got) < total:
                chunk = f.read(total - len(got))
                if not chunk:
                    break
                got += chunk
            f.write(b"STREAM-OK\n" if hashlib.sha256(got).hexdigest() == payload_line.split(" ")[4] else b"STREAM-FAIL sha_mismatch\n")
        except OSError:
            pass
        finally:
            f.close()
            conn.close()
            self._srv.close()


def make_node(port):
    node = AndroidNode("phone", transport_factory=FakeTransport)
    node._transport = FakeTransport()
    node._transport.device = "127.0.0.1:5555"
    node._connected = True
    node._stream_port = port
    node.key_bytes = KEY
    return node


class DirectStreamHandshakeTests(unittest.TestCase):
    def _payload(self):
        return ClipPayload(mime="image/png", data=DATA, origin="laptop")

    def test_honest_device_receives_the_image(self):
        srv = FakeStreamServer("honest")
        result = make_node(srv.port)._try_direct_stream(self._payload())
        srv._thread.join(5)
        self.assertEqual(result, WriteResult.OK)
        self.assertTrue(srv.frame.split(" ", 2)[2].startswith("STREAM phone image/png 0 "))

    def test_impostor_gets_no_image_bytes(self):
        srv = FakeStreamServer("impostor")
        result = make_node(srv.port)._try_direct_stream(self._payload())
        srv._thread.join(5)
        self.assertIsNone(result)  # caller falls back to the ADB chunk path
        self.assertEqual(srv.after_handshake, b"")

    def test_old_handshake_device_fails_over_quickly(self):
        srv = FakeStreamServer("old")
        t0 = time.monotonic()
        result = make_node(srv.port)._try_direct_stream(self._payload())
        elapsed = time.monotonic() - t0
        srv._thread.join(5)
        self.assertIsNone(result)
        self.assertLess(elapsed, 5.0)
        self.assertEqual(srv.after_handshake, b"")


if __name__ == "__main__":
    unittest.main()
