# Offline booth transport check

Run `uv run scripts/live/booth/test_adapter.py`. The test uses the Python MCP SDK on both sides and a memory-only HTTP transport. It does not bind a port or send anything to a camera.

Run `python3 scripts/live/booth/test_parity.py path/to/ratcam` with Python 3.11+ and a `free-hide-v2` recorder to compare decisions and saved journals. Cue times use 30 Hz frames from call start. A graphic takes 30 frames to reveal and must hold for 15 more before `graphic_hide`. Hiding is cleanup: it costs no beat and does not restart the 60-frame gap. Allow 30 frames to clear. A push or graphic needs a settled wide or medium shot, including after a shot expires. Medium holds for 360 frames so a late punchline can push from it; close and a push leave after 240. The recorder's take length is not a live call timeout.

`adapter.application` creates a stateless, POST-only Streamable HTTP app at `/mcp`. The factory requires an exact Host and an injected bearer. A trusted caller outside MCP has to start a call before a producer can initialize a session. The producer includes `X-Ratcam-Call` on every request. Reconnects do not renew the budget. Free text, lifecycle operations, external media and general renderer RPC are not tools.

`guard.Booth` is a single-process, single-event-loop gate. Use one durable ledger in a private directory. Never run multiple workers with separate budgets. `start` records a new opaque call ID before admitting commands. Heartbeat every five seconds. An expired call cannot be resumed. An end or 15 seconds without a heartbeat replaces pending work with a neutral command. Starts and heartbeats are local interfaces only; this slice has no network control route.

The owner must run `pump` as a separate supervised task. `accepted` means queued, not displayed. One pending beat is allowed. Beats expire in 250 ms; a slow or broken sink drops the beat rather than blocking the producer. A dropped beat still costs budget.

## Live bridge

`ratcam live --booth SOCKET` lets a trusted local bridge direct the running camera. Without the flag, the live path is unchanged. `SOCKET` must sit in a folder that is already private (0700). That socket answers only the five `booth.*` commands, so the bridge never needs the control socket, which can also change settings and read or write files. It serves one client at a time, and a new client replaces the last. A request over 4 KB closes the connection.

`bridge.Bridge` joins the guard to that socket. It connects out and listens on nothing. This directory still has no producer listener, installs no service and starts nothing on its own.

```text
idle --open(new id)--> open --end | 15 s without a beat | lens, pack or hat change--> wide --> idle
```

| Event | Who acts | What the camera does |
|---|---|---|
| Call starts | The call monitor calls `open(id)`. The id is spent first, then the renderer opens, then the frame clock starts. | Nothing |
| `open` returns false | The call goes ahead undirected. Never retry the same id. | Nothing |
| Every 5 s | The monitor calls `heartbeat(id)`. The bridge passes it on and never makes its own. | Nothing |
| Call ends | The monitor calls `end(id)` | Fades any graphic and eases to wide in 1 s |
| Monitor dies | The guard and the renderer each count 15 s from the last heartbeat | The same ease to wide |
| Bridge or producer dies | The renderer's own 15 s count. Shot and graphic timers keep running. | The same ease to wide |
| Renderer restarts | The next heartbeat is refused, and the bridge ends the call | Starts wide and stays undirected |
| Renderer restarts between calls | `open` always makes a new connection | Nothing |
| Cue over 4 frames late | The renderer refuses it. It is never retried. | Nothing |
| Lens or pack changes, or a hat goes on | The renderer drops the program at once | Cuts to the plain feed |

A call never resumes after any of these. The renderer repeats every guard, so a faulty bridge can't exceed the beat budget or hold a shot past its timer. `booth.status` reports the phase, the refusals and the accepted beats, without the call id. Those beats are a normal journal that `ratcam booth record` accepts.

Run `uv run scripts/live/booth/test_bridge.py path/to/ratcam` to drive a real renderer process through all of this in about 40 seconds. It opens a loopback camera feed on a free port and two private sockets.

Before any live use, someone other than the author has to review the call monitor, the producer's separate system identity and the network fence.
