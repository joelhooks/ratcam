# A simulated routine

Send this to `execute` with `RATCAM_SIMULATE=true` on the server. It checks for
arm support, sets up timed poses, checks the voice and releases the holds.

```js
const { controls: [arm] } = await puppet.schema("arms.left.pose");
const wave = arm.supported ? { arms: { left: { pose: "waving" } } } : {};

try {
  const routine = await puppet.choreograph([
    { at: 0, pose: { easeMs: 300, eyes: { gaze: "lens" }, body: { head: { roll: 9 } } } },
    { at: 350, pose: { easeMs: 90, ears: { left: { flick: 1 } }, mouth: { noseBob: 0.5 } } },
    { at: 600, pose: { easeMs: 300, body: { head: { roll: -4 } }, ...wave } },
    { at: 1500, pose: { easeMs: 80, eyes: { blink: 1 } } },
    { at: 1650, release: ["eyes.blink", "ears.left"], easeMs: 120 },
  ], { endEaseMs: 400 });

  await puppet.wait(routine.settles_ms);
  const { voice } = await puppet.state();

  if (!voice) {
    await puppet.pose({ easeMs: 90, ttlMs: 400, mouth: { oh: 0.6 } });
    await puppet.wait(500);
  }

  return { ms: routine.settles_ms, voice, waved: arm.supported };
} finally {
  await puppet.release({ easeMs: 400 });
}
```
