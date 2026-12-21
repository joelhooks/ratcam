# Offline booth transport check

Run `uv run scripts/live/booth/test_adapter.py`. The test uses the Python MCP SDK on both sides and a memory-only HTTP transport. It does not bind a port or send anything to a camera.

Run `python3 scripts/live/booth/test_parity.py path/to/ratcam` with Python 3.11+ and a `free-hide-v1` recorder to compare decisions and saved journals. Cue times use 30 Hz frames from call start. A graphic takes 30 frames to reveal and must hold for 15 more before `graphic_hide`. Hiding is cleanup: it costs no beat and does not restart the 60-frame gap. Allow 30 frames to clear. A push or graphic needs a settled wide or medium shot, including after a shot expires. The recorder's take length is not a live call timeout.

`adapter.application` creates a stateless, POST-only Streamable HTTP app at `/mcp`. The factory requires an exact Host and an injected bearer. A trusted caller outside MCP has to start a call before a producer can initialize a session. The producer includes `X-Ratcam-Call` on every request. Reconnects do not renew the budget. Free text, lifecycle operations, external media and general renderer RPC are not tools.

`guard.Booth` is a single-process, single-event-loop gate. Use one durable ledger in a private directory. Never run multiple workers with separate budgets. `start` records a new opaque call ID before admitting commands. Heartbeat every five seconds. An expired call cannot be resumed. An end or 15 seconds without a heartbeat replaces pending work with a neutral command. Starts and heartbeats are local interfaces only; this slice has no network control route.

The owner must run `pump` as a separate supervised task. `accepted` means queued, not displayed. One pending beat is allowed. Beats expire in 250 ms; a slow or broken sink drops the beat rather than blocking the producer. A dropped beat still costs budget. A renderer must enforce its own shot and graphic expiry even when the bridge is stopped. Live operation requires a reviewed trusted lifecycle source, renderer integration and an independent release check. This directory does not install a service.
