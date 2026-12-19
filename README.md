# ratcam — td-editor branch

The technical-director editor for the ShitRat avatar: a procedural low-poly 3D rat, a live
facial rig, and a composable wardrobe ("fits"). The UI is [Rune](https://github.com/anomalyco/rune)
at rev `5a5f8fa6`.

| Crate | What |
|---|---|
| `crates/ratcam-avatar` | `RigParams` (TD control set) and procedural layers (bruxing, nose twitch, whisking, auto blink); the emotion blend space and presets; the procedural rat and its attachment sockets; the fits library and wardrobe rules; a small CPU rasterizer |
| `crates/ratcam-td` | The Rune editor: four viewports, facial control board, emotion blend space, expression presets, perf HUD, wardrobe |
| `fits/` | Item and outfit RON files (see `fits/README.md`) |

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
`curious-whisking`, `smug-crown-adjust`.

Rig-only renders without the editor: `cargo run -p ratcam-avatar --example snap -- out.png Throne`.

## Viewports

The rat is rebuilt as a triangle soup each frame. Four views are rasterized on the CPU in
parallel and handed to Rune as `Pixels`, which redraw without re-running the view. At about
2.2 MP over four views this costs about 8 ms. A wgpu pass is the planned replacement. The
scene format won't change.

## Merging with main

This branch is an orphan: `main` was still uncommitted when it started. `RigParams` here is the
3D control set. `RigParams::to_core_channels` maps it onto `ratcam-core`'s 10 channel names
(TODO: unify once both are on one branch). To merge, add `crates/ratcam-avatar` and
`crates/ratcam-td` to main's workspace members and keep this `[patch.crates-io]` block.
