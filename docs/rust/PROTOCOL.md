# CopyClip wire protocol

This is the byte-level contract between the Windows hub and its peers: ClipBridge on a device (over an adb pipe or the TCP tier), the push listener, and the direct stream. Any hub implementation must produce and accept exactly these bytes. Behaviour is described as it is at HEAD and cited by file and symbol. Vectors that pin it live in `tests/vectors/framing.json` and `tests/vectors/wire.json`.

## Channels

| Channel | Who dials | Port | Framing | Code |
| --- | --- | --- | --- | --- |
| Device line channel over adb | Hub runs `adb -s <serial> shell -T <serve command>` | adb | Plain lines, UTF-8, `\n` | `transports/adb_transport.py` `AdbTransport`, `android/ClipBridge.java` `serve` |
| Device line channel over TCP (Termux tier) | Hub | `tcp_port`, default 8385 | Mutual handshake, then HMAC-sealed lines | `transports/tcp_transport.py` `TcpTransport`, `termux/copyclip_node.py` |
| Push listener | Device or the Android app | `push_port`, default 8387, bound on 0.0.0.0 | Mutual handshake, then one sealed line (plus raw bytes for STREAM) | `transports/push_listener.py` `PushListener` |
| Direct stream to a device | Hub | Port the device announces with `STREAM-PORT` | Mutual handshake, one sealed line, then raw bytes | `nodes/android_node.py` `AndroidNode._try_direct_stream`, `ClipBridge.handleInboundStreamConnection` |

All lines end with `\n`. Readers strip a trailing `\r`. The adb channel must use `adb shell -T`: without it adb allocates a PTY and rewrites `\n` as `\r\n` inside multi-line clips.

## Key

The shared key is the text of `copyclip.key` with surrounding whitespace removed, used as raw bytes. It is never hex-decoded, even though the file normally holds 64 hex characters. `core.config.read_key_file` rejects a key shorter than 32 bytes. The hub sends the same text to devices as `key_hex` inside CONF.

## HMAC framing

`transports/framing.py`. One frame per line:

```text
<seq> <mac> <payload>
```

- `mac` is lower-case hex of HMAC-SHA256(key, UTF-8 of `"<seq>:<payload>"`).
- `seq` is a decimal integer that must be strictly greater than the last accepted one on that connection. The first frame after a handshake must be above 0, so sequence 0 is always rejected as a replay.
- A line with exactly two fields is a frame with an empty payload.
- The MAC compare is constant time. A non-ASCII MAC is a clean rejection, never an exception.
- Python's `int()` also accepts a leading `+`, surrounding spaces, underscores and non-ASCII digits in `seq`. The Rust port accepts ASCII digits only. This is a deliberate tightening and no known sender relies on the looser form.

## Mutual handshake

Used by the TCP tier, the push listener and the direct stream. The side that accepts the connection is the server. Since BUG-026 the order is the same on every channel.

```text
server -> HELLO <nonce>
dialer -> AUTH <hmac(key, nonce)>
server -> AUTH-OK | AUTH-FAIL
dialer -> CHALLENGE <nonce2>
server -> RESPONSE <hmac(key, nonce2)>
```

- Nonces are 16 random bytes as 32 lower-case hex characters (`framing.new_nonce`). The challenge response is lower-case hex of HMAC-SHA256(key, UTF-8 of the nonce).
- The dialer sends no clip byte before RESPONSE verifies. A server that sends its own CHALLENGE instead of waiting is the pre-BUG-026 order and must be refused.
- Handshake lines are limited to 256 bytes at the push listener (`MAX_HANDSHAKE_LINE`) and get 10 s each (`HANDSHAKE_TIMEOUT_S` in Python, `HANDSHAKE_TIMEOUT_MS` in Java). After authentication the push listener allows 60 s for the transfer.
- There is no version negotiation. An old and a new side never complete the handshake, and both fail closed.

## Push listener

One push per connection.

```text
(handshake)
dialer -> <seq> <mac> PUSH <node> <mime> <sens> <b64>
server -> PUSH-OK | PUSH-FAIL <reason>
```

or, for an image:

```text
dialer -> <seq> <mac> STREAM <node> <mime> <sens> <sha256> <bytes>
dialer -> <bytes> raw bytes
server -> STREAM-OK | STREAM-FAIL <reason>
```

- The frame line may be up to 8 MiB (`MAX_FRAME_LINE`). A longer line closes the connection with no reply. An empty line closes it quietly.
- PUSH splits on the first four spaces, so the base64 tail may contain spaces. Fewer than five parts, or a first word other than PUSH, gives `PUSH-FAIL malformed`.
- STREAM has a seven-field form with a camera flag: `STREAM <node> <mime> <sens> <camera> <sha256> <bytes>`, where camera is `1` or `true` (any case). Fewer than six fields gives `STREAM-FAIL malformed`.
- `<node>` equal to `laptop` gives `PUSH-FAIL reserved_name` or `STREAM-FAIL reserved_name`.
- STREAM failures in check order: `bad_length` (not an integer), `oversize` (above the hub's `max_image_bytes`), `truncated` (EOF before all bytes), `read_error`, `sha_mismatch` (compared case-insensitively). An undecodable PUSH body gives `PUSH-FAIL undecodable`.
- A PUSH body that decodes to zero bytes is still `PUSH-OK`. The policy then skips it as empty.
- A MAC or sequence failure closes the connection without a reply.

## Direct stream to a device

The hub dials the port from `STREAM-PORT`, at the device's own address, for images of at least 131,072 bytes when the device has announced a port and a key is set (`AndroidNode._write_image`). Smaller images use the chunk verbs below.

```text
(handshake, the device is the server)
hub    -> <seq=1> <mac> STREAM <node> <mime> <sens> <sha256> <bytes>
hub    -> <bytes> raw bytes
device -> STREAM-OK
```

Any failure returns to the chunk path. The connect timeout is 3 s, handshake lines 10 s, the transfer 60 s.

## Line channel: session start

1. Hub (adb tier): `adb connect <serial>`, which must print "connected", then `adb -s <serial> get-state`, which must print `device`.
2. Hub: `pkill -f com.mohitarora.copyclip.ClipBridge` and the legacy class `me.mohit.copyclip.ClipBridge` (5 s limit), so a helper orphaned by a dropped connection does not keep polling (BUG-016).
3. Hub: `stat -c %s /data/local/tmp/clipbridge.dex`. The dex is pushed only when the remote size differs from the local file. Size, not hash, decides staleness.
4. Hub: starts `CLASSPATH=/data/local/tmp/clipbridge.dex app_process / com.mohitarora.copyclip.ClipBridge serve`.
5. Device: `READY <sdk>` within 15 s, or the hub gives up and retries with backoff.
6. Device: may send `STREAM-PORT <port>` and `LOCK <0|1>` at any time after READY.
7. Hub: sends CONF twice. The first, from the node supervisor right after connect, carries defaults (`push_port` 8387 and no key). The second, from the hub's `on_connect`, carries the key, hub address, real push port and device name. Each is answered with `CONF-ACK`, then `STREAM-PORT` if the device's stream server is up.
8. Hub: `GET`. The device's answer is adopted as that device's baseline (see RUNTIME.md) rather than routed.

## Line channel: verbs

Hub to device:

| Line | Meaning | Device answer |
| --- | --- | --- |
| `SET <b64>` | Write UTF-8 text | `ACK set`, or `DEFER set locked` behind the keyguard, or `DEFER set discarded` |
| `SETS <b64>` | Write sensitive text (Android `EXTRA_IS_SENSITIVE`, auto-wipe on the device) | Same as SET |
| `SETB <id> <mime> <sha256> <bytes> <nchunks>` | Start a chunked image write | Nothing until chunks arrive |
| `SETC <id> <idx> <b64chunk>` | One chunk, idx from 0 | `ACK setc <id> <last-idx>` every 8 chunks, `ACK set` or `DEFER set ...` after the last, `ERR chunk <id> <reason>` on failure |
| `GET` | Re-emit the current clip | `CLIP ...`, `CLIPB/CLIPC ...` or `SKIP ...` |
| `DESC` | Announce the current clip without the body | `DESC ...` |
| `MODE full` or `MODE stamp` | Read content, or only announce changes | `ACK mode <mode>` |
| `CONF <b64 of JSON>` | Settings, see below | `CONF-ACK`, then `STREAM-PORT <port>` if known |
| `PING` | Liveness probe | `PONG` |
| `QUIT` | Stop the helper | none |

Device to hub:

| Line | Meaning | Hub action |
| --- | --- | --- |
| `READY <sdk>` | Helper running | Required as the first line |
| `CLIP <mime> <sens> <b64>` | Clip body. Split on the first three spaces | Decoded leniently, emitted as a clip |
| `DESC <mime> <sens> <ts> <sha256> [<char_len>]` | Change announcement. Split on every space, at least five parts | Dedup check before the body is fetched |
| `CLIPB <id> <mime> <sens> <sha256> <bytes> <nchunks>` | Start of a device image. Extra fields ignored | Rejected if size or count is below 1 or size exceeds `max_image_bytes`. A new id replaces a transfer in progress |
| `CLIPC <id> <idx> <b64chunk>` | One chunk | Out-of-order index aborts. More base64 than `ceil(bytes/3)*4 + 8` aborts. Last chunk triggers SHA-256 verification |
| `STAMP <ts>` | Change seen in stamp mode, no content read | Continuity evidence for the domain |
| `LOCK <0|1>` | Keyguard state | Locked devices get DEFER, the hub drains the outbox on unlock |
| `ACK <verb> ...` | Confirms a write. `ACK setc` only resets the stall timer | Final confirmation for SET and image writes |
| `DEFER <verb> <why>` | Write accepted but parked until unlock | Counts as confirmation |
| `SKIP <mime> <why>` | Clip not sent (sensitive, non-text, empty and others) | Logged at debug |
| `ERR <msg>` | Helper error. `ERR chunk <id> <reason>` for image writes | Logged |
| `STREAM-PORT <port>` | Device stream server port | Enables the direct stream |
| `PONG`, `CONF-ACK` | Replies | Logged at debug |
| `ACK stream <sha>`, `ACK stream-cam <sha>` | Device pushed an image over the push listener | Logged at debug |
| `DEBUG ...` | Device diagnostics | Logged at debug as an unknown frame |

Quirks kept for parity:

- Any `ACK set` confirms the write in flight, whichever clip it refers to. Only one write is ever in flight per node because the hub routes under one lock.
- `ACK setc` carries the transfer id, but the hub does not check it.
- The device sends `ACK setc` when its chunk count reaches a multiple of 8 and is still below the total. The hub waits for that ACK before sending chunk 8, 16, 24 and so on (`idx > 0 and idx % 8 == 0`). Chunk waits are at least 30 s and the final wait at least 60 s, whatever `ack_timeout_s` says.
- A text SET waits `ack_timeout_s` (default 4 s). No answer marks the channel dead and the supervisor reconnects.
- `ERR transport-closed` is injected by the transport itself when its reader ends, so the pump notices at once.
- A transfer id starting with `cam-` marks a camera photo, which is saved as a file on the PC and never put on any clipboard.

## CONF keys

JSON object, base64 encoded. The device persists it to `/data/local/tmp/copyclip_conf.json` and reloads it on start.

| Key | Type | Source |
| --- | --- | --- |
| `allow_sensitive` | bool | config |
| `sensitive_wipe_s` | int, at least 1 on the device | config, truncated to an integer |
| `camera_backup` | bool | config |
| `max_image_bytes` | int | config |
| `key_hex` | text, only when a key exists | key file text |
| `hub_host` | text, only when known | `hub_ip`, or the detected Tailscale address |
| `push_port` | int | config |
| `device_name` | text | node name |

## Base64

Outbound base64 is standard with padding. Inbound decoding follows Python `base64.b64decode` without `validate`:

- non-ASCII text is an error
- ASCII characters outside the alphabet, including spaces, are skipped
- `=` ends the input once a quantum is complete (two pads after two characters, one after three), and `=` in an earlier position is skipped
- a final partial quantum is an error

So `aG k=` decodes to `hi`, `YW=Jj` to `abc`, and `aGk` is an error. The table is `tests/vectors/wire.json` `b64_lenient`. Chunked base64 is joined before decoding, so every chunk except the last must carry a multiple of 3 raw bytes (`CHUNK_BYTES` is 49,152).

## Content identity

- Identity is SHA-256 of the payload bytes alone, without the MIME type, as lower-case hex (`ClipPayload.sha256`). The short form is the first 12 characters.
- Text is UTF-8. CRLF and LF versions of the same text are different clips (BUG-021, open and low).
- Text read from the Windows clipboard is decoded from UTF-16LE with replacement, so a lone surrogate becomes U+FFFD before hashing, and the text is cut at the first NUL.
- `char_len` counts Unicode code points for text and bytes for anything else. ClipBridge reports Java `String.length()`, which counts UTF-16 units, so an emoji is 1 on the PC and 2 on the device. The size check on a DESC compares the device's figure.
