# Ratcam

![The low-poly rat on his live feed, twice. On the left he wears a green crown. On the right he's in a blue wizard hat with his eyes half shut, two agent commands later.](docs/live-swap.jpg)

**A 3D rat for video calls, driven by your coding agent.** Every control in the editor is also a named command. An agent can turn his eyes, change his hat or play a performance while he's live, then get a picture and exact measurements back to check its own work.

His name is ShitRat. He's written in Rust and built entirely from code, so there's no model to download.

## Point your coding agent here

Paste this into Claude Code, Codex or Cursor:

```text
Clone https://github.com/joelhooks/ratcam and read AGENTS.md. Build ratcam-agent, render the rat at 1280x720 in the "Dark wizard" outfit looking at the camera, and show me the picture. Then start the live feed and give me its address.
```

**Agents:** start with [AGENTS.md](AGENTS.md), the full operating guide. The short version is below.

### Build

You need Git, a system linker and a recent Rust toolchain (2024 edition), on macOS or Linux. You don't need a display. The first build takes a few minutes, so run it in the background if your tool has a time limit.

```sh
cargo build -p ratcam-agent
rat=./target/debug/ratcam
```

Don't build `ratcam-cli` by mistake. It makes a different program that's also called `ratcam`.

### 1. Discover

```sh
"$rat" commands list --json        # every command, with JSON Schemas
"$rat" commands describe rig.set   # just one
```

The same list is in [docs/catalogue.json](docs/catalogue.json), so you can read it before you build.

### 2. Act

```sh
"$rat" live --data-dir examples/data > live.log 2>&1 &    # the feed's address is in live.log
"$rat" run fit.equip --target live --params '{"id":"hat.wizard"}'
"$rat" run expression.apply --target live --params '{"preset":"happy-bruxing"}'
```

- **Live:** changes show up in the running feed or editor. The feed only listens on your own computer.
- **Headless:** `--target headless` needs nothing running, but each run starts fresh. To make several changes together, put them in one file and pass it to `eval --batch`, as in step 3.
- **Without the command line:** the feed and the editor also take JSON-RPC 2.0 on a local socket. `"$rat" socket` prints where it is.

A mistake gives you JSON with a reason and usually a hint, and the program exits with an error. An unknown field is never ignored.

### 3. Verify

```sh
"$rat" eval --target headless --data-dir examples/data \
  --batch examples/portrait.json --view persp --size 1280x720 --out rat.png
```

You get `rat.png` and JSON. The [portrait file](examples/portrait.json) dresses him, turns the camera to face him and hides the green lines that show where his eyes point.

`inspect` in the JSON says where his eyes, ears, jaw and nose are, which way each eye points, and how much space each thing he's wearing takes up. So an agent can check that he's looking at you without having to judge a picture.

## Things to try

- **[Make a seedling bow](examples/seedling/README.md).** Change one line of TypeScript and count how many of its 400 hairs get left behind. No build needed.
- **Put him on a call.** In OBS, add a Media Source with the feed's address and `/raw.mjpg`, format `mjpeg`, 30 frames a second. Then use OBS's virtual camera.
- **Make him a hat.** A hat is one small text file. [Here's the format](examples/data/fits/README.md).
- **Open the editor.** It has four views, a wardrobe and a strip that shows what your agent is doing. [Editor guide](docs/td-editor.md).
- **Make a short film.** The [desk tools](scripts/desk/README.md) are an MCP server that takes an agent from script to finished clip. You bring your own voice and renderer, and some steps cost money.

## Where the code is

| Crate | What's in it |
| --- | --- |
| `ratcam-commands` | The commands, the socket and the live feed |
| `ratcam-agent` | The command line above |
| `ratcam-avatar` | The rat, his joints, his wardrobe and the renderer |
| `ratcam-td` | The editor |
| `ratcam-core`, `ratcam-apple`, `ratcam-cli` | The first version, which moved a face in a single photo with LivePortrait on a Mac |

Curious about that first version? Its benchmarks and instructions are in the [original README](https://github.com/joelhooks/ratcam/blob/45754487e5acea8e4129c1ea94dd71f92f1174f8/README.md).

## Licence

The code is [MIT](LICENSE). The ShitRat character art belongs to its owner and isn't covered by that. LivePortrait and its Animals v1.1 weights have their own MIT terms, and the converted models aren't included here.
