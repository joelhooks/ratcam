# ratcam TD editor

The technical-director editor for the ShitRat avatar: a procedural low-poly 3D rat, a live
facial rig, and a composable wardrobe ("fits"). The UI is [Rune](https://github.com/anomalyco/rune)
at rev `5a5f8fa6`.

| Crate | What |
|---|---|
| `crates/ratcam-avatar` | `RigParams` (TD control set) and procedural layers (bruxing, nose twitch, whisking, auto blink); the emotion blend space and presets; the procedural rat and its attachment sockets; the fits library and wardrobe rules; a small CPU rasterizer |
| `crates/ratcam-td` | The Rune editor: four viewports, facial control board, emotion blend space, expression presets, perf HUD, wardrobe |
| `examples/data/` | The one example data root: the shitrat character pack, starter fits (`fits/README.md`), performances |

## Run

```sh
cargo run --release -p ratcam-td                 # window
scripts/mac-bundle.sh && open ~/Applications/RatcamTD.app   # macOS app bundle
```

Headless proofs (no GPU needed):

```sh
target/release/ratcam-td --snap out/throne.png --scene throne --size 1440x900 --scale 2
target/release/ratcam-td --list-scenes
```

Scenes: `default`, `throne`, `wizard`, `dapper`, `studio`, `happy-bruxing`, `ears-back-annoyed`,
`curious-whisking`, `rig-sheet`, `eval-editor`, `smug-crown-adjust`.

Rig-only renders without the editor: `cargo run -p ratcam-avatar --example snap -- out.png Throne`.

## Viewports

The rat is rebuilt as a triangle soup each frame. Four views are rasterized on the CPU in
parallel and handed to Rune as `Pixels`, which redraw without re-running the view. At about
2.2 MP over four views this costs about 8 ms. A wgpu pass is the planned replacement. The
scene format won't change.

## Data

Fits, characters and performances load from the data root selected by `--data-dir`,
then `RATCAM_DATA`, then the platform default. An empty
root falls back to `examples/data/fits`, and `ratcam run data.init` seeds it. The root
`characters` and `performances` symlinks point into `examples/data/` so `ratcam-cli` and
`tools/` defaults keep working until they resolve the data root themselves.

## Relation to ratcam-core

`RigParams` here is the 3D control set. `RigParams::to_core_channels` maps it onto
`ratcam-core`'s 10 channel names (TODO: unify with `ratcam_core::rig::RigParams`). The
agent CLI builds a second `ratcam` binary (`crates/ratcam-agent`). Fold its subcommands
into `ratcam-cli` (`ratcam_commands::cli::main`) and drop the duplicate.
