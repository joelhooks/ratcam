# Driving ratcam as an agent

Everything the TD editor can do is a command in one catalogue (`crates/ratcam-commands`).
The UI is one client of it. The CLI, the control socket and the Rat Stack cartridge are
others. Whatever a human can click, an agent can call, with the same result.

From the repository root, build the command line. The first build takes a few minutes, so run it in the background if your tool has a time limit. Don't substitute `ratcam-cli`: it builds a different program also named `ratcam`.

```sh
cargo build -p ratcam-agent
export PATH="$PWD/target/debug:$PATH"
```

Only the editor and `--editor-png` need the second program. Build it when you want one of them: `cargo build -p ratcam-td`.

`ratcam --help` lists every form. `ratcam live` keeps running, so start it in the background with its output in a file.

## Rat Stack

With Node 24, run `pnpm install --frozen-lockfile` once, then
`RATCAM_SIMULATE=true pnpm ratcam execute 'return await puppet.schema("eyes")'`.
For the local MCP servers, grants, live hat example and typed client, see
[packages/ratcam](packages/ratcam/README.md). Run `pnpm generate` after a catalogue change.

## Discover

```sh
ratcam commands list                 # names, effects, descriptions
ratcam commands list --json          # + params/result JSON Schemas (the cartridge input; also docs/catalogue.json)
ratcam commands describe rig.set
```

Effects: `read` (query or render), `edit` (changes editor state; undoable unless
`undoable: false`), `files` (reads or writes fits/outfits on disk), `live` (controls for the live feed). Params reject unknown fields, so typos fail loudly and come with a hint.

## Act

```sh
ratcam run rig.set --params '{"gaze_yaw": 20, "bruxing": 0.8}'
ratcam run gaze.target --params '{"view": "persp"}'      # eye contact with the perspective camera
ratcam batch examples/throne-look.json                   # atomic, one undo step
ratcam run performance.play --params '{"path": "examples/data/performances/hello.json"}'
```

`--target auto` (the default) uses the running editor's socket if there is one, else a headless
session. Force it with `--target live` or `--target headless`. Replies to `run`, `batch` and `eval` name their target.

## Verify (no window needed)

For a clean picture from the front, without the lines that show where his eyes point:

```sh
ratcam eval --target headless --data-dir examples/data --batch examples/portrait.json \
            --view persp --size 1280x720 --out rat.png
```

For four views and the whole editor (needs `ratcam-td`):

```sh
ratcam eval --param outfit=Studio --param expression=curious-whisking --param gaze=persp \
            --out out/eval.png --view quad --editor-png out/editor.png
```

This prints JSON: what was applied, the PNG path, `state` (rig, pose, worn fits, cameras) and
`inspect`. `inspect` holds eye centres and unit gaze directions, lid edges, ear tips and normals,
jaw and nose tips, socket frames, and every worn item's world bounding box. `--editor-png` also
renders the full Rune editor headless. Eval params can be rig fields (`gaze_yaw=20`), `valence`,
`arousal`, `expression`, `outfit`, `equip=id[:variant]`, `unequip`, `gaze=persp|x,y,z` or `t`.

## Author fits

Write `<data root>/fits/items/<name>.ron` (format in `examples/data/fits/README.md`; `ratcam run data.paths` shows the root), then `ratcam run fits.list`. New items
appear, and any problems come back as `errors[]`, each with `file`, `message` and `hint`. The
running editor picks the item up on the same call.

## Control socket

The running editor serves newline-delimited JSON-RPC 2.0 at `ratcam socket` (`$XDG_RUNTIME_DIR/ratcam/td.sock`,
or `$TMPDIR/ratcam/td.sock` on macOS). The directory is 0700 and the socket 0600. Methods are command
names:

```json
{"jsonrpc":"2.0","id":1,"method":"expression.apply","params":{"preset":"happy-bruxing"}}
```

Calls show live in the window. Turn on the AGENT toggle to see the activity strip, which lists
recent calls with their source (ui, agent, cli, batch, perf).

## Live camera

For the 3D call view, run `RATCAM_GLB=<name> ratcam live --data-dir <root>` with
`characters/<name>/character.json` and its sibling GLB. Without the variable, the renderer
checks a pack manifest at the root, then `characters/shitrat3d/character.json`. Missing or
invalid packs fall back to the procedural rat. The 3D feed starts uncrowned; equip a hat
to extend the crop upward. Voice levels above -44 dBFS blend rounded and open vowels
with the jaw. Use `--trace-frames` to log frame times, misses and applied weights to stderr.

`ratcam live` renders the perspective view as a webcam (1280x720 at 30 fps by default; for the procedural rat on an
Apple M-series Mini that's about 7 ms raster plus 6 ms JPEG a frame, roughly 40% of one core). It
serves MJPEG on 127.0.0.1 only (`/raw.mjpg` for ffmpeg/OBS Media Source, `/stream.mjpg` and `/`
for browsers, `/frame.jpg`, `/status`), and the same control socket as the editor, so every
command works live:

```sh
ratcam run expression.apply --params '{"preset":"happy-bruxing"}'   # lands in the next frame
ratcam run live.set --params '{"chroma": true}'                     # green key; also idle, look_aways, mouth_gain, bg
ratcam run live.voice --params '{"db": -18}'                        # jaw from a voice level (15-60 Hz)
ratcam run live.status                                              # fps, render/encode ms, clients, mouth
ratcam run live.listen --params '{"db": -20}'                        # caller, never jaw input
ratcam run gesture.play --params '{"name":"wave"}'                   # wave or beat
ratcam run gesture.release                                          # ease back to rest
ratcam run live.set --params '{"talking_gestures":false}'             # manual gestures only
ratcam run live.set --params '{"quiet_holds":false}'                 # return to the original acting layer
ratcam run live.set --params '{"refocus":false}'                     # disable the returning caller's attention shift
ratcam run live.set --params '{"listening_blink":true}'              # blink before the post-refocus nod
ratcam run live.set --params '{"acting":false}'                       # legacy idle for comparison
```

The v4 live eye-contact pose layers breathing, glances, phrase blinks and listening nods.
With a compatible `gestures/gestures.json` under the data root, empty paws rest in frame
and alternate on speech accents. A hand prop or another expression takes precedence.
The OBS tap listens for a separate `Caller` input (override with `--caller`).
It sends meter values only. No caller input is required.

`ratcam live --booth SOCKET` adds guarded camera direction for one call at a time. That socket
serves only `booth.*`; see `scripts/live/booth/README.md` for the lifecycle. Off by default.

`live.set setup_shot` (off by default) is one automatic medium cut on the rat's first phrase of a
call. The call monitor sends `live.call {"call": "<opaque id>", "up": true}` at pick-up and at least
every 15 s, then `"up": false` at hang-up. A missed heartbeat, a hat, a lens change or switching it
off returns to wide for the rest of that call. With `--booth`, the booth owns the camera instead.

Procedural idle life (random blinks, eye contact with the lens with micro-saccades and look-aways, a slow
head sway) and the voice-driven jaw are layered on the rig per frame; the rig you set is not
changed. `scripts/live/` runs it next to OBS: `ratcam-live.sh start|stop|status|obs-setup|live|still|shot`,
`obsws.py` (stdlib obs-websocket client; the password is read from OBS's own config) and
`voice_tap.py` (lip-sync from OBS's own audio meter for an input, so no audio device is opened).
OBS reads `/raw.mjpg` through a Media Source (`ffmpeg_source`, format `mjpeg`, `framerate=30`,
no buffering): about 60–90 ms from a command to OBS. Browser Sources work too where OBS's CEF does.
Proof helpers: `latency.py`, `clip.py` (records the OBS scene via source screenshots), `sample.sh`
(fps/CPU every 30 s).
