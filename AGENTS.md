# Driving ratcam as an agent

Everything the TD editor can do is a command in one catalogue (`crates/ratcam-commands`).
The UI is one client of it. The CLI, the control socket and (later) the rat-stack cartridge are
others. Whatever a human can click, an agent can call, with the same result.

## Discover

```sh
ratcam commands list                 # names, effects, descriptions
ratcam commands list --json          # + params/result JSON Schemas (the cartridge input; also docs/catalogue.json)
ratcam commands describe rig.set
```

Effects: `read` (query or render), `edit` (changes editor state; undoable unless
`undoable: false`), `files` (reads or writes fits/outfits on disk), `live` (camera output,
reserved). Params reject unknown fields, so typos fail loudly and come with a hint.

## Act

```sh
ratcam run rig.set --params '{"gaze_yaw": 20, "bruxing": 0.8}'
ratcam run gaze.target --params '{"view": "persp"}'      # eye contact with the perspective camera
ratcam batch examples/throne-look.json                   # atomic, one undo step
ratcam run performance.play --params '{"path": "examples/data/performances/hello.json"}'
```

`--target auto` (the default) uses the running editor's socket if there is one, else a headless
session. Force it with `--target live` or `--target headless`. Every reply names its target.

## Verify (no window needed)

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
