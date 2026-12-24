# Fixed-step acting comparisons

With a fresh checkout, start with [Replaying a take](#replaying-a-take). The built-in rat can replay a take without a character pack. The bundled demo below needs a separate character bundle that isn't in this repository.

## Scripted webcam clips

Put dry WAVs beside a JSON cue sheet. `start_ms` is absolute, not a gap after the last line. Overlap is allowed. Optional `text` is for the reader, not a timing signal.

```json
{
  "lines": [
    {"speaker":"caller", "wav":"question.wav", "start_ms":300},
    {"speaker":"rat", "wav":"answer.wav", "start_ms":2350}
  ],
  "gain_db":{"caller":-6},
  "end_ms":6200
}
```

With uv, FFmpeg and ffprobe installed, run `uv run scripts/live/demo.py NEW_DIR --script cues.json --bundle BUNDLE`. Use a private copy of the room-lit character bundle with `bin/ratcam` and `data/` on a Metal host. This generates a close-framed 1280×720, 30 fps H.264/AAC `demo.mp4`. No OBS, capture device or live socket is involved. Keep recordings, scripts and rendered files outside the repository.

The tool converts WAVs to 48 kHz mono and applies optional speaker gains before mixing. Only the rat stem drives speech; the caller drives listening. `end_ms` must include all the audio. Omit it for up to nine settling frames. Clips are limited to 899 frames, just under 30 seconds.

For split rendering, omit `--bundle`, replay the resulting `take.json` into `NEW_DIR/replay` as below, then run `uv run scripts/live/demo.py NEW_DIR --finish`. Run the cue tests with `uv run --with numpy python scripts/live/test_demo.py`.

## Replaying a take

Use `ratcam live --replay take.json --out take-a --fps 30 --size 1280x720` to run the live actor and renderer without opening the camera server or control socket. The output directory must be new. Use the same data pack, executable, renderer, size, frame rate and JPEG quality for every take.

```json
{
  "seed": 19,
  "warm_frames": 300,
  "settings": {"acting": true, "voice_src": "play", "weight_shift": false},
  "levels": [[-120, -120], [-15, -120], [-20, -120]]
}
```

`settings` takes `live.set` parameters. Warm frames advance the actor and renderer in silence but produce no output. Each subsequent row supplies `[speech_dBFS, caller_dBFS]` at the start of one frame. Row zero corresponds to audio sample zero. At 48 kHz and 30 fps, advance exactly 1,600 samples per row. Use explicit silence rather than dropping rows. The selected speech source receives every row; replay does not simulate network jitter or meter fallback.

For sound-driven lips, set `voice_src` to `play` and compare `sound_shapes` off/on with the same optional top-level `bands` array. Provide one six-number row per level. The live equivalent is `live.voice` with `src: "play"`, `db` and one `bands` row. Missing bands or meter fallback use loudness alone.

Use the trailing 30 ms of mono PCM normalized to ±1. Sum Hann-windowed real FFT power in five half-open bands bounded by 80, 390, 950, 1450, 3200 and 7600 Hz. Divide by their combined power (floor 1e-6). The sixth number is the last third's mean square relative to the first third in dB (add 1e-10 to both before dividing). These are acoustic hints, not phoneme labels. With bands present, `mouth.jsonl` records the rendered jaw and weights in AA, EE, OH, M, TH, B order. The ordinary trace still reports the shared loudness envelope.

`muzzle_follow` adds overlapping nose, pad, upper-lip, chin and whisker motion during active playback on the v4 eye-contact shot. It requires idle and acting enabled. The renderer applies the extra motion only if all four morphs (`pad_push`, `nose_bob`, `upper_lip_lift`, `chin_drop`) exist. Optional `ease_nose` starts half the rise on the attack and carries the crest and release one frame behind the jaw, except on M/B seals or a frame interval of 50 ms or more. With `muzzle_follow` on, `muzzle.jsonl` records the requested offsets, total proposed `whisker_fan` and `whisker_sweep`, and `muzzle_ready` per frame. When `muzzle_ready` is false these are preview values only: even the extra fan is suppressed.

`paw_weight` plants empty paws during idle acting in the eye-contact shot. It needs the existing gesture tracks, both `paw_curl_l` and `paw_curl_r` morphs and a v4 `character.json` with `paw_rest`. Its `rotations` map holds the six arm joints’ local XYZW deltas after bind; `pad_l` and `pad_r` are points in each paw node’s local metres. The solver holds those points through body motion and releases the gesturing side for the authored beat. Held props bypass both sides. `paws.jsonl` records left then right contact positions in model millimetres, release and curl weights, the six arm rotations and spine transform. Null weights mean the solver did not apply.

`paw_cushion` requires `paw_weight` and both `paw_press_l` and `paw_press_r` shapes. It carries the left wrist earlier on return and adds a separate `press` weight to each paw row. Pressure follows landing and the supporting shoulder, not voice volume. With either shape missing, the original return and curl remain unchanged.

`fibre_light` is an optional Metal material comparison, independent of the acting controls. It requires a v4 pack with normalized RGBA8 `COLOR_1` on every Groom (2), Coat (1), Pinna (2), Foot (6), Nose (1) and Lip (1) primitive. RGB multiplies linear albedo by the sample times 1.25 (byte 204 is neutral). Alpha means baked occlusion on hair and undercoat, transmission on skin. It never changes coverage. Missing or partial sets use the original materials. The CPU preview shows the tint, not the two hair highlights or transmitted light. For a matched comparison, hold the pack and lighting constant and compare the acting, speech, muzzle and paw traces as well as the pictures.

`soft_mouth` requires `fibre_light` and a complete normalized RGBA8 `COLOR_2` set on Jaw down Groom, Coat, Foot (6), Nose, Lip, Rose, Throat and Tongue. The same RGB gain carries local tint and contact shadow with the moving surfaces. Alpha varies skin matte strength without changing coverage. On Rose, alpha ≥ 0.5 identifies the 35 cleft vertices, zero the 58 backing vertices. No triangle may mix them. Missing sets fall back to the fibre materials. Compare the first opening to each side’s closed frame: a fixed count of dark pixels also measures the chin shadow.

`photo_camera` (default off) is a Metal daylight effect. It exposes the room before compositing, then applies depth-dependent softness, a display-space tone curve and fine grain before readback. Grain uses a fixed seed and the rendered frame ordinal including warm-up, independent of the actor seed. Keep warm-up identical for comparisons. Solid backgrounds and software rendering bypass the effect.

`room_light` is off by default. It requires daylight, `photo_camera`, `fibre_light`, `soft_mouth` and a complete v4 transport pack. Each mesh’s `extras.roomTransfer` array parallels its primitives. Entries are null or indices of dense, non-normalized U8 SCALAR accessors. A triple holds window visibility and indirect return (divide by 255), then pigment gain (divide by 128). Groom uses one triple per sequential triangle; Coat, Pinna, Foot, Nose, Lip and Orbit use one per vertex. The Metal shader replaces coat attenuation rather than applying occlusion twice. Only the planted paw rig adds the depth-tested sill and moving pad shadows. Check release and contact separately.

`face_fill` (default off) adjusts only the indirect return on the facial coat under `room_light`. The weight follows the rest geometry, not the camera. Compare open and closed eyes, both cheek planes and the chest in matched frames.

`setup_shot` (default off) cuts to the medium framing on the rat's first phrase of a call, holds for 12 seconds and eases back to wide over one. The phrase must start at least 2 seconds in, so the caller sees the wide shot first and the cut never lands inside a word. It happens once per call. In replay the call comes up at output frame zero, and `setup.json` records the cut as a `director` journal. Replaying that journal with `setup_shot` off gives identical frames. (On Metal, a busy GPU can shift a few pixels between any two runs of the same take; rerun before blaming the camera.) It needs `acting`, `close_frame` and nothing worn, and a take can't also carry a `director` journal.

`camera` (optional, top level) is a camera track for an edited clip: one `[zoom, x, y]` row per output frame. `zoom` scales the field of view against the `close_frame` lens, from 0.2 to 1, and smaller is closer. `x` and `y` place the face in the picture, 0 to 1, y down. It needs the character pack and `close_frame`, and it replaces `director` and `setup_shot`. It never changes the acting.

`no_blink` (optional, top level) is a list of `[first, last]` output frames, both included, where he keeps his eyes open. A hold takes and lets go only while they're open. A blink already under way at `first` finishes, and one under way at `last` stays hidden. `lids` in `trace.jsonl` is what was drawn, so check it for a late blink.

For live timing, compare `/status` snapshots from the same process. `stats.late_frames` counts missed publication deadlines, matching `--trace-frames`. `stats.over_budget_frames` counts frames taking longer than one target period (33⅓ ms at 30 fps), even if the schedule differs. `stats.max_frame_ms` is the longest tick-to-publication time since startup, not a windowed maximum. These include JPEG encoding, not downstream OBS or call latency. `render_ms` and `encode_ms` are averages. Replay cannot measure live timing.

The output is concatenated JPEGs (`frames.mjpg`) and one status row per frame (`trace.jsonl`). For example, mux a matching audio track with:

```sh
ffmpeg -f mjpeg -framerate 30 -i take-a/frames.mjpg -i sound.wav \
  -map 0:v -map 1:a -c:v libx264 -pix_fmt yuv420p -qp 16 -g 30 -bf 0 -sc_threshold 0 \
  -c:a aac -movflags +faststart take-a.mp4
```

Run two independent controls before changing one setting. Compare decoded frames, audio, first mouth opening and traces. For listening-only comparisons, check that the entire speech segment still matches before judging. Record the seed, warm-up, audio phase, level derivation and pixel tolerance with the results. Label the suite **fixed-step acting**. Measure timing and lip-sync separately with the real output pipeline; replay does not measure presentation latency.
