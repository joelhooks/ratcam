# Fixed-step acting comparisons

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

The output is concatenated JPEGs (`frames.mjpg`) and one status row per frame (`trace.jsonl`). For example, mux a matching audio track with:

```sh
ffmpeg -f mjpeg -framerate 30 -i take-a/frames.mjpg -i sound.wav \
  -map 0:v -map 1:a -c:v libx264 -pix_fmt yuv420p -qp 16 -g 30 -bf 0 -sc_threshold 0 \
  -c:a aac -movflags +faststart take-a.mp4
```

Run two independent controls before changing one setting. Compare decoded frames, audio, first mouth opening and traces. For listening-only comparisons, check that the entire speech segment still matches before judging. Record the seed, warm-up, audio phase, level derivation and pixel tolerance with the results. Label the suite **fixed-step acting**. Measure timing and lip-sync separately with the real output pipeline; replay does not measure presentation latency.
