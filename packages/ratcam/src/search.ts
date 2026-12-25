import { defineContract } from "@rat-stack/capability/contract";
import { implement } from "@rat-stack/capability/implement";
import { Effect, Schema } from "effect";

import { ratcamCapabilities, ratcamMounts } from "./capabilities.js";
import { controlAt } from "./controls.js";
import type { ControlInfo } from "./controls.js";
import { examples } from "./examples.js";
import { expressionPresets, gestures } from "./live.js";
import { handHomeMs, ownerOf, policy } from "./policy.js";
import { posePaths, wiresOf } from "./pose.js";
import { armPoses, handPresets, rangeText } from "./puppet.js";
import { Readiness } from "./puppet.js";
import { RatcamDriver, type SchemaReport } from "./driver.js";
import { RatcamFailure } from "./errors.js";
import { methodSafety } from "./safety.js";

export const SearchHit = Schema.Struct({
  kind: Schema.Literals(["method", "control", "preset", "example", "rule"]),
  name: Schema.String,
  about: Schema.String,
  use: Schema.String,
  supported: Schema.optionalKey(Schema.Boolean),
  status: Schema.optionalKey(Readiness),
  on_air_cleared: Schema.optionalKey(Schema.Boolean),
  score: Schema.Finite,
});

type Entry = Omit<typeof SearchHit.Type, "score">;

const guestCalls = new Map([
  ["puppet.pose", 'puppet.pose({ ttlMs: 2000, eyes: { gaze: "lens" } })'],
  [
    "puppet.set",
    "puppet.set({ patch: { eyes: { blink_l: 1 } }, ttl_ms: 500 })",
  ],
  ["puppet.release", 'puppet.release(["arms.left"], { easeMs: 400 })'],
  [
    "puppet.choreograph",
    "puppet.choreograph([{ at: 0, pose: { ears: { left: { flick: 1 } } } }], { endEaseMs: 400 })",
  ],
  ["puppet.reset", "puppet.reset({ ease_ms: 400 })"],
  ["puppet.panic_reset", "puppet.panicReset()"],
  ["puppet.state", "puppet.state()"],
  ["puppet.schema", 'puppet.schema("arms.left")'],
  ["puppet.wait", "puppet.wait(500)"],
  ["ratcam.live_status", "puppet.status()"],
  ["ratcam.live_set", "puppet.live({ idle: true })"],
  ["ratcam.expression_apply", 'puppet.expression("eye-contact")'],
  ["ratcam.gaze_target", 'puppet.gaze({ view: "persp" })'],
  ["ratcam.gesture_play", 'puppet.gesture("wave")'],
  ["ratcam.gesture_release", "puppet.endGesture()"],
  ["ratcam.fit_equip", 'puppet.equip("hat.wizard", { allowProgramChange: true })'],
  ["rig.set", "tools.rig.set({ gaze_yaw: 5 })"],
  ["ratcam.fit_unequip", 'puppet.unequip("audio.headphones")'],
  ["ratcam.outfit_load", 'puppet.outfit("Studio")'],
  ["ratcam.snapshot_render", 'puppet.snapshot("look-1", { view: "persp" })'],
  [
    "ratcam.batch",
    'puppet.batch([{ command: "live.set", params: { idle: true } }])',
  ],
]);

const aboutOf = new Map<string, string>(
  ratcamCapabilities.map(({ contract }) => [
    contract.name,
    contract.description,
  ])
);

const methods: readonly Entry[] = [...ratcamMounts.codeMode.names].map(
  ([address, contract]) => ({
    kind: "method",
    name: address,
    about: aboutOf.get(contract) ?? address,
    use: guestCalls.get(address) ?? `tools.${address}({})`,
  })
);

const friendlyExamples = new Map<string, Schema.Json>([
  ["stage.unequip", ["headTop"]],
  ["stage.graphic", { id: "bargain_bin", side: "right" }],
]);

const sampleOf = (path: string, control: ControlInfo): Schema.Json => {
  const { example, safe, hard, rest } = control;

  if (example !== undefined) {
    return friendlyExamples.get(path) ?? example;
  }

  const [, most = 0] = safe[0] ?? [];
  const [, limit = 0] = hard[0] ?? [];

  return Array.isArray(rest) ? rest : most || limit;
};

const poseCall = (path: string, value: string) => {
  const parts = path.split(".");
  const open = parts.map((part) => `${part}: `).join("{ ");

  return `puppet.pose({ ${open}${value}${" }".repeat(parts.length - 1)} })`;
};

const airText = (path: string) => {
  return new Map([
    ["speech", "Refused while he talks, unless overrideLipsync"],
    ["program", "Requires produce; on air also pass allowProgramChange"],
    ["free", "Check server clearance before going on air"],
  ]).get(ownerOf(path));
};

const controlEntry = (path: string): readonly Entry[] => {
  const wires = wiresOf(path);
  const [wire = path] = wires;
  const control = controlAt(path) ?? controlAt(wire);

  if (control === undefined) {
    return [];
  }


  const range =
    control.kind === "number"
      ? `${rangeText(control.hard, control.safe)} (${control.unit}).`
      : "";

  return [
    {
      kind: "control",
      name: path,
      about: [
        wires.length > 1 ? "Both sides at once." : "",
        `${control.about}.`,
        range,
        `Rest ${JSON.stringify(control.rest)}.`,
        `${airText(wire)}.`,
      ]
        .filter(Boolean)
        .join(" "),
      use: poseCall(path, JSON.stringify(sampleOf(path, control))),
    },
  ];
};

const presets: readonly Entry[] = [
  ...armPoses.map((name): Entry => ({
    kind: "preset",
    name: `arm pose ${name}`,
    about: `The ${name} arm pose.`,
    use: `puppet.pose({ ttlMs: 2000, arms: { left: { pose: "${name}" } } })`,

  })),
  ...handPresets.map((name): Entry => ({
    kind: "preset",
    name: `hand ${name}`,
    about: `Ready-made ${name} hand. Set single fingers beside it to adjust.`,
    use: `puppet.pose({ arms: { left: { hand: "${name}" } } })`,

  })),
  ...expressionPresets.map((name): Entry => ({
    kind: "preset",
    name: `expression ${name}`,
    about: `Whole-face ${name} look on today's rat.`,
    use: `puppet.expression("${name}")`,
  })),
  ...gestures.map((name): Entry => ({
    kind: "preset",
    name: `gesture ${name}`,
    about: `Authored paw ${name} on today's rat.`,
    use: `puppet.gesture("${name}")`,
  })),
];

const blocked = methodSafety
  .filter(({ onAir }) => onAir === "blocked")
  .map(({ method }) => method)
  .join(", ");


const rules: readonly Entry[] = [
  {
    kind: "rule",
    name: "voice lip-sync guard",
    about:
      "While he talks, mouth shapes, jaw, tongue and voiceGain are refused with LipsyncGuarded. Smirks and the muzzle still work.",
    use: "if (!(await puppet.state()).voice) { … } or overrideLipsync: true",
  },
  {
    kind: "rule",
    name: "mouth budget",
    about:
      "jawOpen, aa, ee, oh, th, m and b share a total of 1. More than that is scaled down together.",
    use: "puppet.pose({ mouth: { jawOpen: 0.28, aa: 0.6 } })",
  },
  {
    kind: "rule",
    name: "on air guard",
    about: `A running ratcam live is on air. Camera, light, background, props and clothes require produce even off air. On air also pass allowProgramChange. Timed holds default to 8 s on air, 60 s at most. Legacy scene changes persist. Never available here: ${blocked}.`,
    use: "puppet.pose({ allowProgramChange: true, camera: { zoom: 1.2 } })",
  },
  {
    kind: "rule",
    name: "on-air clearance",
    about: "Check the running program's policy. If absent, the program decides which requests it accepts.",
    use: 'puppet.pose({ arms: { left: { pose: "talking" } } })',
  },
  {
    kind: "rule",
    name: "letting go",
    about: `release and reset ease home in ${policy.ease_ms} ms unless told otherwise. On air nothing lets go faster than ${policy.ease_min_on_air_ms} ms, and a hand always takes ${handHomeMs}. Off air, 0 is at once. Only panicReset is quicker, at ${policy.panic_ease_ms}.`,
    use: "puppet.reset({ ease_ms: 400 })",
  },
  {
    kind: "rule",
    name: "readiness status",
    about:
      "Read supported for the current program. Status and clearance are included only when reported.",
    use: 'puppet.schema("eyes")',
  },
  {
    kind: "rule",
    name: "priority, mode and ttl",
    about:
      "additive adds on top. ttlMs lets go by itself. The highest priority shows, default 50, where the server has layers; otherwise the latest call wins and notes say so.",
    use: 'puppet.pose({ mode: "additive", ttlMs: 1500, body: { head: { yaw: 8 } } })',
  },
];

const corpus: readonly Entry[] = [
  ...methods,
  ...posePaths.flatMap(controlEntry),
  ...presets,
  ...rules,
  ...examples.map(({ name, about, code }): Entry => ({
    kind: "example",
    name,
    about,
    use: code,
  })),
];

const synonyms = new Map([
  ["wave", ["waving"]],
  ["eyelid", ["blink"]],
  ["wink", ["blink"]],
  ["finger", ["hand"]],
  ["hat", ["equip"]],
  ["clothes", ["outfit"]],
  ["stop", ["reset", "release"]],
  ["undo", ["release", "reset"]],
  ["sequence", ["choreograph"]],
  ["animate", ["choreograph"]],
  ["routine", ["choreograph"]],
  ["lipsync", ["voice", "mouth"]],
  ["viseme", ["mouth"]],
  ["emergency", ["panic"]],
  ["ik", ["target", "arms"]],
  ["fk", ["upperarm", "forearm"]],
]);

const wordsOf = (text: string): readonly string[] =>
  text
    .replaceAll(/(?<lower>[a-z])(?<upper>[A-Z])/gu, "$<lower> $<upper>")
    .toLowerCase()
    .split(/[^a-z0-9]+/u)
    .filter((word) => word.length > 0);

const indexed = corpus.map((entry) => ({
  entry,
  name: wordsOf(entry.name),
  about: new Set(wordsOf(`${entry.about} ${entry.kind} ${entry.status ?? ""}`)),
}));

const stem = (word: string) =>
  word.length > 3 && word.endsWith("s") ? word.slice(0, -1) : word;

const scoreWord = (
  word: string,
  { name, about }: (typeof indexed)[number]
): number => {
  const root = stem(word);

  if (name.some((part) => stem(part) === root)) {
    return 10;
  }

  if (root.length > 2 && name.some((part) => part.startsWith(root))) {
    return 5;
  }

  return about.has(word) || about.has(root) ? 2 : 0;
};

export const searchPuppet = (query: string, limit = 8, offset = 0, report?: typeof SchemaReport.Type) => {
  const asked = [...new Set(wordsOf(query))];
  const related = asked.flatMap((word) => synonyms.get(stem(word)) ?? []);

  const scored = indexed
    .map((item) => ({
      ...item.entry,
      score:
        asked.reduce((sum, word) => sum + scoreWord(word, item), 0) +
        related.reduce((sum, word) => sum + scoreWord(word, item) / 2, 0),
    }))
    .filter(({ score, kind }) =>
      asked.length === 0 ? kind === "method" : score > 0
    )
    .toSorted((a, b) => b.score - a.score || a.name.length - b.name.length);

  const matches = scored.slice(offset, offset + limit).map(entry => {
    if (!report || entry.kind !== "control") return entry;
    const [wire] = wiresOf(entry.name);
    const row = report.controls.find(c => c.path === (controlAt(entry.name)?.path ?? wire));
    if (!row) return entry;
    const { supported, status, on_air_cleared } = row;
    return {
      ...entry, supported,
      ...(status === undefined ? {} : { status }),
      ...(on_air_cleared === undefined ? {} : { on_air_cleared }),
    };
  });
  const next = offset + matches.length;

  return {
    matches,
    total: scored.length,
    next: next < scored.length ? { offset: next } : null,
  };
};

export const searchContract = defineContract("search", {
  annotations: { readOnly: true, idempotent: true },
  description:
    'Find what the camera rat can do: controls with ranges, readiness and on-air clearance, ready-made poses, methods, safety rules and working scripts. Try "wave", "left hand point" or "lip-sync". Each match\'s `use` line runs in `execute`.',
  failure: RatcamFailure,
  input: Schema.Struct({
    query: Schema.String,
    limit: Schema.optionalKey(
      Schema.Int.check(Schema.isBetween({ minimum: 1, maximum: 25 }))
    ),
    offset: Schema.optionalKey(Schema.Natural),
  }),
  output: Schema.Struct({
    matches: Schema.Array(SearchHit),
    total: Schema.Natural,
    next: Schema.NullOr(Schema.Struct({ offset: Schema.Natural })),
  }),
});

export const searchCapability = implement(
  searchContract,
  Effect.fn("Ratcam.search")(({ query, limit, offset }) =>
    Effect.flatMap(RatcamDriver, driver => Effect.map(driver.schema, report => searchPuppet(query, limit, offset, report)))
  )
);
