# ratcam

A small avatar game engine for a neural-rendered character: a live, talking rat that holds eye contact and shows rat emotions. Here that means ShitRat, a crowned rat on an e-waste throne. It's built for video calls, so the renderer's camera *is* the caller's eye.

Rust workspace. Apple hardware first (Core ML on the GPU), with a renderer seam for CUDA/TensorRT nodes later.

## Architecture

```
 cues: state · affect · speech · phrase · look          performance files (.perf)
            │                                                  │
            ▼                                                  ▼
 ┌─ behaviour engine (ratcam-core::behaviour) ─────────────────────────────┐
 │ fixed-step sim at 120 Hz, deterministic per seed                        │
 │  • animation state machine: idle / listen / think / talk (crossfaded)   │
 │  • emotion blend space: valence × arousal → pose, bruxing, boggling     │
 │  • additive procedural layers: gaze look-at + saccades (eyes lead,     │
 │    head follows), blink scheduler, breathing, nose twitch, talk jaw     │
 └──────────────────────────────┬──────────────────────────────────────────┘
                                │ RigParams (10 named channels), interpolated
                                ▼  by the render loop at 30–60 fps
 ┌─ rig solver (ratcam-core::kp) ──────────────────────────────────────────┐
 │ rig params → implicit keypoints: head pose rotation, per-character      │
 │ blendshapes on expression offsets, stitching MLP (pure Rust, ~10 µs)   │
 └──────────────────────────────┬──────────────────────────────────────────┘
                                │ kp_source, kp_driving (21×3 each)
                                ▼
 ┌─ RenderBackend (trait) ─────────────────────────────────────────────────┐
 │ ratcam-apple: Core ML on the GPU via objc2                               │
 │   once per character: appearance features F (kept resident) + motion M │
 │   per frame: warp W → decode G → 512×512 RGB                            │
 │ later: CUDA/TensorRT backend (C++ behind FFI only where needed)         │
 └──────────────────────────────┬──────────────────────────────────────────┘
                                │
                                ▼
 render placement: local, or a remote render node that receives
 RenderRequest{seq, pts, character, rig} and returns timestamped frames +
 audio on one clock (seam defined; transport not built yet)
                                │
                                ▼
 output: video file (CLI today) → virtual camera (CoreMediaIO extension, later)
```

There are no meshes, physics or scene graph. The "renderer" is a neural portrait rig, and the engine's job is to drive it well.

### Crates

| crate | what |
|---|---|
| `ratcam-core` | behaviour sim, state machine, emotion blend space, procedural layers, rig, keypoint solver, character packs, performance files, `RenderBackend` trait, `NullBackend`, frame-budget timing. Platform-free. |
| `ratcam-apple` | `AppleBackend`: loads the converted Core ML models, caches appearance features, renders frames. Builds empty on non-Apple hosts. |
| `ratcam-cli` | `ratcam render`, `ratcam rig`, `ratcam bench`. |

**The technical-director editor will be a [Rune](https://github.com/anomalyco/rune) app** (GPU-rendered native Rust UI) in its own crates. It binds to what the core already exposes:

- `Channel::ALL`, `RigParams`, and the pack's `RigLimits`, for sliders;
- `Sim::cue(...)` for driving state, affect, speech and look;
- `Sim::snapshot()`, which serialises state, affect, emotion weights, gaze target/eye/head, blink, speech and rig;
- `GazeLayer::saccades` and `BlinkLayer::events` for timelines;
- `FrameBudget::stats()` for per-stage timing.

### Character packs are data

```
characters/shitrat/
  character.json    hand-placed crop, rig controls (keypoint deltas), limits,
                    emotion anchors, behaviour tuning, calibration findings
  source_256.png    256×256 network input
```

Rig controls are linear blendshapes on the rig's implicit keypoints, **calibrated on this face** with `tools/rat_probe.py`, which perturbs every keypoint and maps where the image changes, and `tools/rat_controls.py`, which renders control sheets. On the throne rat, keypoints 11/13/15/16 are the eyelids, 19/20/17/14 the mouth and nose, and 4/10 the ears. The full-resolution reference art is not in this repo.

### Performances are files

```
fps 30
duration 13.5
key 2.40 head_yaw 0            # keyframe (smooth | linear | step)
key 2.80 head_yaw -16
chatter 6.2 8.0 jaw 8 0.8      # additive oscillation: bruxing
blink 4.48                     # blink pulse
cue 5.8 speak 8.6 4.5          # behaviour-engine cue (state, affect, speak, phrase, look)
```

`performances/rat_test.perf` is fully explicit: gaze hold, a look-away to think, the return, bruxing with boggling, ears back with a squint, and talking. `performances/behaviour_demo.perf` contains only cues; the sim decides everything else. Rust (`perf.rs`) and Python (`tools/perf.py`) evaluate the format identically.

## The rat test (Apple, M5 Max)

Can a LivePortrait-class rig animate a photoreal rat face with explicit gaze, blink, jaw and ear controls at webcam rate on Apple silicon?

**Yes on an M5 Max.** The rat stays a rat in every frame. Eye contact, the look-away and return, blinks, the talking jaw (incisors show), bruxing and ears all read. Limits are listed below.

Per-stage Core ML timings, 512×512 output, appearance features computed once and cached, `ratcam bench`:

| stage | where | median |
|---|---|---|
| F appearance features (once per character) | GPU | 10.3 ms |
| M motion extractor (once per character) | GPU | 2.1 ms |
| rig → keypoints (pose, blendshapes, stitching) | CPU, Rust | 0.01 ms |
| W warp (dense motion + 3-D feature warp) | GPU | 13.0 ms |
| G SPADE decoder → 512×512 | GPU | 17.2 ms |
| readback to RGB8 | CPU | 2.1 ms |
| **frame total** | | **32.2 ms → 30.4 fps end to end** |

- **Neural Engine:** not usable for this rig. The warp fails ANE compilation and falls back to CPU (~1.1 s). On macOS 27, warp + decode on the ANE produced a wrong image (15 dB). On macOS 26 the decoder alone was correct but 2.3× slower than the GPU (40.6 ms).
- **Fused W+G** is slower than the two separate calls (34.7 vs 30.4 ms), so split is the default.
- **Accuracy:** Core ML fp16 matches PyTorch fp32 at 52 dB PSNR. Rust and Python renders of the same performance are bit-identical.

### Compared: Ampixa talkinghead's distilled renderer

`tools/ampixa_rat_test.py` runs the same performance, rig controls and hand-placed crop through [Ampixa/talkinghead](https://github.com/Ampixa/talkinghead) (Apache-2.0). That is a channel-pruned LivePortrait/Ditto renderer with human-trained extractors.

- **Detector:** MediaPipe, Ampixa's face detector, finds **no face** in the rat (full image, crop, or 256 input). The hand-placed crop bypasses it.
- **Speed (M5 Max):** warp 13.3 ms on all units, decoder 17.3 ms on the **Neural Engine**, where it is correct at 51 dB. That is about the same per-frame cost as the Animals rig, but split across GPU and ANE, so the two stages can overlap.
- **Rat test: fails.** The blink, squint and jaw controls don't land on the rat through the human-trained extractors, and a 16° head turn smears the frame. The LivePortrait Animals weights keep the rat controllable.

Its ANE-friendly decoder is the thing to borrow: distil or prune the Animals decoder so it runs on the ANE and frees the GPU for the warp.

### What made it fast enough

LivePortrait's warp module uses two 5-D `grid_sample` calls and rank-6 tensors, which Core ML can't run. Its 3-D convolutions also run slowly on Apple GPUs. `tools/lp_common.py` re-expresses the module exactly (max error < 1e-5):

1. **3-D grid sample from 2-D ops:** bilinear-sample every depth slice, then blend the slices with a tent weight on z.
2. **Rank ≤ 5 dense motion:** the 22 keypoint motions share one sampled volume.
3. **Depth-major layout:** the 16-deep feature volume is held as `(D, C, H, W)`. Each `Conv3d` becomes one batched `conv2d`, with the kernel depth folded into output channels, plus shifted adds. This took the warp from **100 ms to 13 ms**.

### Limits found

- The throne rat's eyes are black beads. Eye-only gaze moves only the highlight, so eye contact comes from aiming the head, which the gaze layer does: eyes lead, head follows.
- `blink < -0.5` (wide-eyed) leaks a human iris into the bead eyes, so the boggle stays shallow.
- `ears > 1` ghosts the hidden left ear out from behind the crown.
- 512×512 output from a 920 px crop. Upscaling and a paste-back into a wider frame are not done yet.

## Reproduce

```bash
# 1. LivePortrait (MIT) + Animals v1.1 weights
git clone https://github.com/KwaiVGI/LivePortrait third_party/LivePortrait
uv venv -p 3.12 .venv && source .venv/bin/activate
uv pip install "torch==2.7.0" "torchvision==0.22.0" coremltools numpy opencv-python-headless pyyaml huggingface_hub imageio-ffmpeg
for f in appearance_feature_extractor motion_extractor spade_generator warping_module; do
  hf download KwaiVGI/LivePortrait liveportrait_animals/base_models_v1.1/$f.pth --local-dir third_party/LivePortrait/pretrained_weights; done
hf download KwaiVGI/LivePortrait liveportrait_animals/retargeting_models/stitching_retargeting_module.pth --local-dir third_party/LivePortrait/pretrained_weights

# 2. convert to Core ML (+ stitching.bin) and check the 3-D rewrites against the original
(cd tools && python convert_coreml.py --out ../models --check)

# 3. Python reference rat test and per-stage Core ML bench
(cd tools && python rat_test.py --models ../models --out ../out/rat_test_py)
(cd tools && python bench_coreml.py --models ../models --out ../out/bench_py.json)

# 4. the engine
cargo test -p ratcam-core                       # behaviour engine incl. gaze timing rules
cargo build --release
./target/release/ratcam render --pack characters/shitrat --perf performances/rat_test.perf --models models --out out/rat_test.mp4
./target/release/ratcam render --pack characters/shitrat --perf performances/behaviour_demo.perf --models models --out out/behaviour.mp4
./target/release/ratcam bench  --pack characters/shitrat --models models --frames 300
```

`ratcam render` pipes frames to `ffmpeg`. Pass `--ffmpeg PATH` or set `RATCAM_FFMPEG`.

## Licences

- **ratcam code:** MIT (see `LICENSE`).
- **LivePortrait code and weights** (KwaiVGI, including the Animals v1.1 weights): MIT, per the upstream repository and the Hugging Face model card. The converted Core ML models are derivatives of those weights and are not committed.
- **Not used:** LivePortrait's face detection relies on InsightFace models, which are non-commercial research only. Its Animals mode normally relies on X-Pose, which is also non-commercial and does not run on macOS. ratcam uses neither: the crop is hand-placed and the rig is driven by explicit controls. **If a later phase adds X-Pose or InsightFace keypoints, that path is non-commercial.**
- **ShitRat character art:** belongs to its owner and is not covered by the MIT licence. Only the 256×256 network input is included.

## TD editor and agent CLI

`ratcam-td` is a Rune technical-director editor for the 3D avatar. It has:

- a procedural low-poly rat with a live facial rig;
- four viewports;
- a valence × arousal blend space and expression presets;
- a composable wardrobe ("fits") loaded from RON files.

`ratcam-commands` is its command catalogue. The editor UI, its control socket and the agent CLI (`crates/ratcam-agent`) are all clients of it. See [`docs/td-editor.md`](docs/td-editor.md) and [`AGENTS.md`](AGENTS.md).

## Data root

Characters, converted models, fits and performances are runtime data. They aren't part of the repo, except for one example in [`examples/data/`](examples/data/): the shitrat character pack (`character.json` plus the 256 crop), the starter fits library, and the example performances. The data root resolves in this order:

1. `--data-dir <dir>`
2. `$RATCAM_DATA`
3. `~/Library/Application Support/ratcam` on macOS, or `$XDG_DATA_HOME/ratcam` (default `~/.local/share/ratcam`) on Linux.

```
<data root>/
  characters/<name>/   character.json, source image, converted Core ML models
  fits/items/          *.ron wardrobe items
  fits/outfits/        *.ron outfits
  performances/        *.perf, *.json
```

`ratcam run data.paths` shows the resolved paths. `ratcam run data.init` copies the example into an empty data root; it never copies models or weights.

Converted Core ML models and weights are never committed. `.gitignore` excludes them.
