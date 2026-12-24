# Ratcam

![A low-poly grey rat in a green crown with a red jewel, holding a scepter topped with a USB plug. Green lines show where his eyes point.](docs/throne.png)

Ratcam is a 3D rat you can put on a video call. His name is ShitRat. He has a crown, a scepter made from a USB plug, and opinions about eye contact.

This repo has the low-poly version, built entirely from shapes in Rust. Pose him in an editor, render a still from the command line, or send a live picture to OBS. You can change his expression, aim his eyes and swap his hat without downloading a model.

## Make a picture

On Linux or macOS, start in the repository root with Git, a system linker and a recent Rust toolchain that supports the 2024 edition. The command interface uses Unix sockets. You don't need a display for these pictures. Building the editor also fetches [Rune](https://github.com/anomalyco/rune) at the revision in `Cargo.toml`.

```sh
cargo build -p ratcam-agent
rat=./target/debug/ratcam
"$rat" eval --target headless --data-dir examples/data --batch examples/throne-look.json --view persp --out throne.png
```

Open `throne.png`. The terminal also prints JSON with the pose, the clothes he's wearing and the direction each eye points. Try a different outfit and compare the four views:

```sh
"$rat" eval --target headless --data-dir examples/data --param outfit=Studio --param expression=curious-whisking --param gaze=persp --view quad --out studio.png
```

Use `ratcam-agent` for these examples. The older `ratcam-cli` package builds a different program with the same name. In a new terminal, set `rat` again.

## Drive the rig

```sh
"$rat" commands list
"$rat" commands describe rig.set
"$rat" run rig.set --target headless --params '{"gaze_yaw":20,"bruxing":0.8}'
```

Each headless run starts fresh. To keep several edits together, put them in a file like [the throne example](examples/throne-look.json) and pass it to `eval --batch`. For a running editor or feed, use `--target live`. Without a target the program tries the local socket first, then falls back to a new headless session.

The [editor](docs/td-editor.md) has four views, expression presets and a wardrobe. To include a picture of the editor with `--editor-png`, build `ratcam-td` alongside `ratcam`. Try changing a hat in [the example fits](examples/data/fits/README.md). Each item names a place on the body and the slots it occupies. Two hats that need the same slot normally replace one another.

See [the command guide](AGENTS.md) for the control socket and [the catalogue](docs/catalogue.json) for parameters and result types.

## Live picture

```sh
"$rat" live --data-dir examples/data
```

Open the address it prints in a browser. The server listens on this computer only. It aims for 1280 by 720 at 30 frames a second. For an OBS Media Source use the same address with `/raw.mjpg` as the path, format `mjpeg` and frame rate 30. `/frame.jpg` gives you one frame. `/status` reports how long drawing and encoding take.

The feed uses the built-in rat unless you supply a compatible character manifest and GLB file. There's no GLB in the repository. The feed is an MJPEG stream, not a system camera device.

## Desk clips

The [desk tools](scripts/desk/README.md) make short films without changing the live picture. Approve a script, make a card, cue it to a word and check the finished cut. Run the MCP server with `uv`. It reads standard input and writes to standard output. You supply the style files. To draw the film you also need your own renderer and FFmpeg. Some optional services cost money. Check the dry run before sending anything.

## Where the code lives

| Crate | What to look for |
| --- | --- |
| `ratcam-avatar` | The 3D rat, rig, wardrobe and CPU rasterizer |
| `ratcam-commands` | Command definitions, editor state, socket and live feed |
| `ratcam-agent` | The command line used above |
| `ratcam-td` | The Rune editor |
| `ratcam-core` | Performance timing, rig controls and keypoint maths |
| `ratcam-apple` | The Core ML renderer for the original experiment |
| `ratcam-cli` | Render and benchmark that experiment |

## Where it started

The first renderer moved a face in a single picture with LivePortrait. On an M5 Max, rewriting the 3D warp as a stack of flat operations cut that step from 100 ms to 13 ms. The full frame took 32.2 ms at 512 by 512, with 30.4 frames a second measured end to end. Those numbers are for the portrait experiment, not the 3D feed. The [original README](https://github.com/joelhooks/ratcam/blob/45754487e5acea8e4129c1ea94dd71f92f1174f8/README.md) has the benchmarks, limits and instructions for repeating the test on a Mac.

## Licences

Ratcam code is [MIT](LICENSE). The ShitRat character art belongs to its owner and isn't covered by that licence. The LivePortrait code and Animals v1.1 weights are MIT under their own terms. The converted Core ML models are not included.
