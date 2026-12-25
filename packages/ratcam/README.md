# @rat-stack/ratcam

Drive the local camera from TypeScript, the CLI or MCP. Node 24 and pnpm are
enough for the simulator. From the repository root, run `pnpm install --frozen-lockfile`.
It builds both workspace packages.

For a real camera, run these in one terminal:

```sh
cargo build --release -p ratcam-agent
target/release/ratcam live --data-dir examples/data
```

Start the code-mode MCP server in another terminal (or set this command and
environment in your MCP client):

```sh
RATCAM_GRANT=produce node packages/ratcam/dist/mcp.js
```

The default grant is `perform`.

- `perform` moves the rat: body, face, eyes, voice-driven mouth, gestures and performances.
  `release()`, `reset()` and “all” beats let go of the rat, not the scene.
- `produce` is required for clothes, props, camera, lights, background and green screen,
  on air or off.
- **Emergency exception:** `panicReset()` always resets the whole puppet, including
  scene holds, under `perform` and `produce`. `observe` cannot reset anything.

**For producers:** On servers with `puppet.*`, a producer's routine is protected only while it holds the camera, lighting or stage. To protect all of it, set one of those in the first beat.

On those servers, release-all and reset normally stop the running routine.
Under `perform`, a protected routine keeps running and can move the rat again.
You can't replace it with another routine. If repeated changes prevent a
performer from stopping an unprotected routine, release-all and reset let go
of the rat's controls and say so in `notes`. To stop that routine, call
`puppet.choreograph([{at:0,release:["all"]}])`. With direct MCP, call
`puppet__choreograph` with `{"beats":[{"at":0,"release":["all"]}]}`.

A running feed counts as on air, so also pass `allowProgramChange` for the hat.
Acting settings such as `idle`, `look_aways` and `mouth_gain` stay under `perform`.
Speech controls remain guarded while the rat talks.
Use `search` with `{"query":"hat"}`, then give `execute` this function body as `code`:

```js
await puppet.equip("hat.wizard", { allowProgramChange: true })
return await tools.rig.inspect({})
```

## Other entry points

- Direct MCP over stdio: `RATCAM_GRANT=produce node packages/ratcam/dist/main.js mcp`.
  Call `ratcam__fit_equip` with `{"id":"hat.wizard","allowProgramChange":true}`.
- One program: `pnpm ratcam execute 'return await puppet.schema("eyes")'`.
  This requires a feed unless you set `RATCAM_SIMULATE=true`. Try the [routine](routine.md).
- Raw CLI: `pnpm ratcam fit.equip --id hat.wizard`, then `pnpm ratcam rig.inspect`.
  Like the Rust CLI it has full local authority, **not** MCP grants. Without a socket
  it runs a fresh headless process per command. Put `ratcam` on PATH or set `RATCAM_BIN`.
- TypeScript: save this as `packages/ratcam/inspect.ts` after installation.
  Run `node packages/ratcam/inspect.ts` with the Rust binary on PATH or set `RATCAM_BIN`.

```ts
import { Effect } from "effect"
import { commands, programLayer } from "@rat-stack/ratcam"

console.log(await Effect.runPromise(
  commands["rig.inspect"].handler({}).pipe(Effect.provide(programLayer()))
))
```
  Use `socketLayer({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 10000 })`
  for a running feed, or `autoLayer` with the same options.

Both MCP servers use the local Unix socket (`RATCAM_SOCKET` overrides discovery).
Use `RATCAM_GRANT=observe` for read-only access. The Node sandbox is for trusted
local programs, not hostile code. Only explicitly mounted tools are available.

- Batches accept a fixed list of leaf commands. If one fails, clothes and rig roll
  back, but live settings and gestures can stick. Raw rig writes are off-air only.
- Set `RATCAM_SNAPSHOT_DIR` for stills.
- Read `unsupported` and `notes` in the reply. `puppet.schema()` reports `supported`
  on both protocols. It only includes status and on-air clearance when the running
  program supplies them. The simulator implements the puppet protocol, not geometry inspection.

On servers without `puppet.*`:

- Poses use rig, gaze and gesture commands without easing.
- Nothing protects a producer's routine. Any performer's release-all, reset, routine or timed pose ends it.
- A named release that restores idle can overwrite any change made
  between the read and the release.
- There is only one routine queue. A short timed pose can end a longer pose or
  routine early and return the rat to idle. Idle means `eye-contact`, even if a
  producer had set `neutral`. Green screen and clothes persist until changed.
- Additive poses read the current rig before setting a clamped total. If two callers
  add at the same time, one addition can be lost. Use absolute poses in routines:
  the value at a future beat is unknown, so additive beats are refused.

## Timing a line

With the public `ratcam live` running as above, run `pnpm ratcam timing` and
open the printed address. Press **Play line** or change a slider to replay.
This replaces the current performance and any pose you set by hand.
Set `arm_l_raise` with `rig.set`; `rig.inspect` returns it as `pose.arms.0.raise` (0 is his left, 1 his right).
The default `perform` grant is enough.
**Robot** moves on every word. **Eye** is our taste, not a measurement.
After the biggest sweep his arm sinks back if there's time. That doesn't count as another move.
Playback aims for 30 pictures a second. In our tests at that rate, 100 ms moves
usually landed no more than one picture (33 ms) late. One took two extra pictures. Check `fps` in
`target/release/ratcam run live.status --target live`. Below 30, quick moves land later.

- **Words that get a move** (`wordShare`): choose the strongest words first.
- **Time one move takes** (`moveMs`): how long a hand travels.
- **Hand against the word** (`handFromWordMs`): land before (negative) or after the word starts.
- **Head against the hand** (`headFromHandMs`): finish the turn before (negative) or after the hand lands.
- **Still before a move** (`stillBeforeMs`): leave this gap between whole gestures, dropping lighter words. Zero allows overlap.

Bright words get a move. Crossed-out words lost theirs to the pause.
Use **Copy settings** to save the JSON as `timing.json`. To play without a page:

```sh
pnpm ratcam timing timing.json
pnpm ratcam execute "return await puppet.timing($(cat timing.json))"
```

For your own line, save a JSON array like
`[{"word":"Look","start":0.6,"weight":1},{"word":"here","start":1.2,"weight":0.4}]`
in `words.json`. Set weights by hand from 0 to 1. Use increasing starts in
seconds (up to 60 seconds and 200 words). Run `pnpm ratcam timing --words words.json`
for the page, `pnpm ratcam timing timing.json words.json` for one play, or pass
the array as the second argument to `puppet.timing(settings, words)`. The
returned plan gives landing times (`t`) and travel times (`d`) in seconds.
For planning without a feed, import `planTiming(settings, words)` from `@rat-stack/ratcam`.

## Checks

Run `pnpm generate` after changing the catalogue. `pnpm typecheck && pnpm lint && pnpm test`
checks the cartridge. The live proof looks for a debug build or `RATCAM_BIN`
and saves frames to `out/ratcam-proof`.

To remove the cartridge, stop the MCP process and remove its client entry, both
workspace packages and the root pnpm files. Rust runs independently.
