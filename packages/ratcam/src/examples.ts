export interface Example {
  readonly name: string;
  readonly about: string;
  readonly code: string;
}

export const hello: Example = {
  name: "look and flick an ear",
  about: "Eye contact, a head tilt and one ear flick. Safe on air.",
  code: `return await puppet.pose({
  easeMs: 200,
  ttlMs: 1500,
  eyes: { gaze: "lens" },
  body: { head: { roll: 8 } },
  ears: { left: { flick: 0.8 } },
});`,
};

export const wink: Example = {
  name: "wink",
  about:
    "Wink at the lens with a smirk. Check puppet.schema for support first.",
  code: `return await puppet.pose({
  easeMs: 120,
  ttlMs: 900,
  eyes: { gaze: "lens", blinkL: 1, blinkR: 0 },
  mouth: { smirkL: 0.7 },
});`,
};

export const pointAtLens: Example = {
  name: "reach and point",
  about:
    "Reach the left hand to a place and point. This example runs off air.",
  code: `const { on_air } = await puppet.state();
if (on_air) return "try this example off air";
return await puppet.pose({
  easeMs: 350,
  ttlMs: 2500,
  arms: { left: { target: [22, -16, 28], hand: "point" }, right: { plant: 1 } },
});`,
};

export const curiousRoutine: Example = {
  name: "curious hello routine",
  about:
    "A multi-beat routine, safe on air. It plays on ratcam's clock, checks his voice before touching the mouth, and always lets go.",
  code: `const { controls: [arm] } = await puppet.schema("arms.left.pose");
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
}`,
};

export const safeEdit: Example = {
  name: "change only if nobody else has",
  about: "Use the revision so two agents don't fight over him.",
  code: `const { revision } = await puppet.state();
try {
  return await puppet.pose({ revision, whiskers: { fan: 0.8 }, ttlMs: 2000 });
} catch (error) {
  if (error._tag === "RevisionConflict") return "someone else moved him";
  throw error;
}`,
};

export const examples: readonly Example[] = [
  hello,
  wink,
  pointAtLens,
  curiousRoutine,
  safeEdit,
];
