import { Effect, Layer, Match, Predicate, Schema } from "effect";

import {
  controlAt,
  controlNames,
  controls,
  nearest,
  sidePairs,
  under,
} from "./controls.js";
import { RatcamDriver, emptyPatch } from "./driver.js";
import {
  InvalidPose,
  LipsyncGuarded,
  OnAirGuarded,
  PanicHold,
  RatcamRejected,
  RevisionConflict,
} from "./errors.js";
import type { RatcamFailure } from "./errors.js";
import { clampFlat, flatNames, numbersOf, openOut, spanOf } from "./limits.js";
import type { Flat, Numbers } from "./limits.js";
import type { Batch, BatchCommand, FitEquip, LiveSet } from "./live.js";
import {
  airEaseMs,
  easeFor,
  homeMs,
  ownedBy,
  ownerOf,
  policy,
  poseSettleMs,
  ttlFor,
  voiceDuckMs,
  voiceReturnMs,
  wayHome,
} from "./policy.js";
import { Vec3, armPoses, defaultPriority } from "./puppet.js";
import type {
  Held,
  LiveStatus,
  PuppetChoreography,
  PuppetRelease,
  PuppetReset,
  PuppetSetRequest,
  PuppetState,
  PuppetStateQuery,
  Receipt,
  Waiting,
} from "./puppet.js";
import {
  lengthOf,
  longestReach,
  padLength,
  shoulderOf,
  subtract,
} from "./reach.js";
import type { Readiness } from "./puppet.js";

// Invented simulator: one disconnected eye effect and one missing ear control.
// These examples exercise all three statuses without describing a real model.
const statusOfName = (path: string): Readiness => {
  if (path === "eyes.eye_boggle") return "needs_wiring";
  if (path === "ears.right.tip_deg") return "needs_new_art";
  return "works_today";
};

const simulatedPolicy = {
  not_cleared_for_air: ["left", "right"].flatMap(side =>
    ["target_mm", "upperarm_deg", "forearm_deg", "palm_aim", "paw_deg"].map(key => `arms.${side}.${key}`)
  ),
};

type Json = Schema.Json;

interface Track {
  readonly from: number;
  readonly speed: number;
  readonly to: number;
  readonly start: number;
  readonly long: number;
}

const still = (value: number): Track => ({
  from: value,
  speed: 0,
  to: value,
  start: 0,
  long: 0,
});

const endOf = ({ start, long }: Track) => start + long;

const sample = (track: Track, now: number) => {
  if (now >= endOf(track)) {
    return { value: track.to, speed: 0 };
  }

  const { from, long } = track;
  const at = Math.max(0, now - track.start) / long;
  const gone = track.to - from;
  const run = track.speed * long;

  return {
    value:
      from + gone * at * at * (3 - 2 * at) + run * at * (1 - at) * (1 - at),
    speed: (gone * 6 * at * (1 - at) + run * (1 - at) * (1 - 3 * at)) / long,
  };
};

const go = (track: Track, now: number, to: number, long: number): Track => {
  const { value, speed } = sample(track, now);

  return { from: value, speed, to, start: now, long };
};

const goCalmly = (
  track: Track,
  now: number,
  to: number,
  long: number
): Track => ({
  from: sample(track, now).value,
  speed: 0,
  to,
  start: now,
  long,
});

interface Hold {
  readonly name: string;
  readonly additive: boolean;
  readonly priority: number;
  readonly values: readonly Track[];
  readonly weight: Track;
  readonly until: number | null;
  readonly out: number;
  readonly script: number;
  readonly overVoice: boolean;
  readonly leaving: boolean;
}

interface Pick {
  readonly name: string;
  readonly priority: number;
  readonly value: Json;
  readonly weight: Track;
  readonly until: number | null;
  readonly out: number;
  readonly script: number;
  readonly goneAt: number | null;
}

interface Step {
  readonly at: number;
  readonly ease: number;
  readonly out: number;
  readonly mode: "override" | "additive" | "release";
  readonly flat: Flat;
  readonly release: readonly string[];
  readonly ttl: number | undefined;
}

interface Script {
  readonly id: number;
  readonly start: number;
  readonly ends: number;
  readonly next: number;
  readonly steps: readonly Step[];
  readonly hold: boolean;
  readonly overVoice: boolean;
  readonly priority: number;
}

interface World {
  readonly holds: readonly Hold[];
  readonly picks: readonly Pick[];
  readonly script: Script | null;
  readonly revision: number;
  readonly panics: number;
  readonly panicUntil: number;
  readonly worn: readonly string[];
}

interface Placing {
  readonly mode: Step["mode"];
  readonly ease: number;
  readonly until: number | null;
  readonly script: number;
  readonly overVoice: boolean;
  readonly priority: number;
}

const wayOut = (ease: number) => (ease === 0 ? policy.ease_ms : ease);

const isPoint = Schema.is(Vec3);

const numberControls = controls.filter(({ kind }) => kind === "number");

const pickNames = controlNames.filter(
  (name) => controlAt(name)?.kind !== "number"
);

const speechNames = [
  "jaw_open",
  "viseme_aa",
  "viseme_ee",
  "viseme_oh",
  "viseme_th",
  "viseme_m",
  "viseme_b",
].map((name) => `mouth.${name}`);

const placeArm = ["target_mm", "pole_deg", "plant"];

const jointArm = ["upperarm_deg", "forearm_deg"];

const isArmPose = Schema.is(Schema.Literals(armPoses));

const quickestOf = (name: string, value: unknown) =>
  name.endsWith(".pose") && isArmPose(value) ? poseSettleMs[value] : 0;

const longest = ({ picks }: Flat, ease: number) =>
  Math.max(ease, ...[...picks].map(([name, value]) => quickestOf(name, value)));

const notDrawn = (
  flat: Flat,
  onAir: boolean
): readonly (typeof Waiting.Type)[] => {
  const paired = sidePairs.flatMap(([, left, right]) => {
    const value = flat.numbers.get(left)?.[0];

    return value !== undefined && value === flat.numbers.get(right)?.[0]
      ? [left, right]
      : [];
  });

  const shows = (name: string) =>
    paired.some((side) => side === name) ||
    (!onAir && name.startsWith("arms.") && !/\.(?:thumb|press)$/u.test(name));

  return flatNames(flat)
    .map((control) => ({ control, status: statusOfName(control) }))
    .filter(
      ({ control, status }) => status !== "works_today" && !shows(control)
    );
};

const listed = (names: readonly string[]) =>
  names.slice(0, 3).join(", ") +
  (names.length > 3 ? ` and ${names.length - 3} more` : "");

export interface FakeRatOptions {
  readonly onAir?: boolean;
  readonly worn?: readonly string[];
  readonly outfits?: Readonly<Record<string, readonly string[]>>;
}

export const makeFakeRat = ({
  onAir: startsOnAir = false,
  worn = [],
  outfits = {},
}: FakeRatOptions = {}) => {
  let now = 0;
  let onAir = false;
  let air = still(0);
  let level = 0;
  let voice = false;
  let voiceUntil = 0;
  let gate = still(1);
  let scripts = 0;
  let live: typeof LiveSet.Type = { idle: true, acting: true };
  const calls: string[] = [];

  let world: World = {
    holds: [],
    picks: [],
    script: null,
    revision: 0,
    panics: 0,
    panicUntil: 0,
    worn,
  };

  const listen = () => {
    if (level > 0) {
      voiceUntil = now + policy.voice_hang_ms;
    }

    const speaking = now < voiceUntil;

    if (speaking !== voice) {
      voice = speaking;
      gate = speaking
        ? goCalmly(gate, now, 0, voiceDuckMs)
        : goCalmly(gate, now, 1, voiceReturnMs);
    }
  };

  const setAir = (next: boolean) => {
    if (next === onAir) {
      return;
    }

    onAir = next;
    air = goCalmly(air, now, next ? 1 : 0, airEaseMs);

    if (next) {
      const end = now + policy.ttl_on_air_ms;

      world = {
        ...world,
        holds: world.holds.map((hold) =>
          hold.leaving || hold.script !== 0
            ? hold
            : { ...hold, until: hold.until ?? end }
        ),
        picks: world.picks.map((pick) =>
          pick.goneAt !== null || pick.script !== 0
            ? pick
            : { ...pick, until: pick.until ?? end }
        ),
      };
    }
  };

  const leave = (hold: Hold, asked: number, hurry = false): Hold => {
    const ease = hurry ? asked : homeMs(hold.name, asked, onAir);

    return hold.leaving && endOf(hold.weight) <= now + ease
      ? hold
      : { ...hold, leaving: true, weight: goCalmly(hold.weight, now, 0, ease) };
  };

  const drop = (pick: Pick, asked: number, hurry = false): Pick => {
    const ease = hurry ? asked : homeMs(pick.name, asked, onAir);

    return pick.goneAt !== null && pick.goneAt <= now + ease
      ? pick
      : {
          ...pick,
          goneAt: now + ease,
          until: null,
          weight: goCalmly(pick.weight, now, 0, ease),
        };
  };

  const letGo = (
    matches: (held: { name: string; script: number }) => boolean,
    ease: number,
    hurry = false
  ) => {
    world = {
      ...world,
      holds: world.holds.map((hold) =>
        matches(hold) ? leave(hold, ease, hurry) : hold
      ),
      picks: world.picks.map((pick) =>
        matches(pick) ? drop(pick, ease, hurry) : pick
      ),
    };
  };

  const letGoNames = (
    names: readonly string[],
    ease: number,
    hurry = false
  ) => {
    letGo(({ name }) => names.some((group) => under(name, group)), ease, hurry);
  };

  const homeIn = (names: readonly string[], ease: number) => {
    const named = ({ name }: { readonly name: string }) =>
      names.some((group) => under(name, group));

    return Math.max(
      ease,
      ...world.holds
        .filter((hold) => named(hold) && hold.leaving)
        .map(({ weight }) => endOf(weight) - now),
      ...world.picks
        .filter(named)
        .map(({ goneAt }) => (goneAt === null ? 0 : goneAt - now))
    );
  };

  const putNumbers = (name: string, given: Numbers, placing: Placing) => {
    const additive = placing.mode === "additive";

    const current = world.holds.find(
      (hold) =>
        hold.name === name &&
        hold.additive === additive &&
        hold.priority === placing.priority
    );

    const next: Hold = {
      name,
      additive,
      priority: placing.priority,
      values: given.map((value, index) => {
        const track = current?.values[index];

        return track === undefined
          ? still(value)
          : go(track, now, value, placing.ease);
      }),
      weight: go(current?.weight ?? still(0), now, 1, placing.ease),
      until: placing.until,
      out: wayOut(placing.ease),
      script: placing.script,
      overVoice: placing.overVoice,
      leaving: false,
    };

    world = {
      ...world,
      holds: [...world.holds.filter((hold) => hold !== current), next],
    };
  };

  const putPick = (name: string, value: Json, placing: Placing) => {
    const ease = Math.max(placing.ease, quickestOf(name, value));

    const next: Pick = {
      name,
      value,
      priority: placing.priority,
      weight: go(still(0), now, 1, ease),
      until: placing.until,
      out: wayOut(ease),
      script: placing.script,
      goneAt: null,
    };

    world = {
      ...world,
      picks: [
        ...world.picks.filter(
          (pick) => pick.name !== name || pick.priority !== placing.priority
        ),
        next,
      ],
    };
  };

  const isStanding = (name: string) =>
    world.holds.some((hold) => hold.name === name && !hold.leaving);

  const plants = ({ numbers, picks }: Flat): Flat => {
    const alone = ["arms.left", "arms.right"].filter(
      (arm) =>
        numbers.has(`${arm}.plant`) &&
        !numbers.has(`${arm}.target_mm`) &&
        !isStanding(`${arm}.target_mm`)
    );

    return {
      numbers: new Map(
        [...numbers].filter(
          ([name]) => !alone.some((arm) => name === `${arm}.plant`)
        )
      ),
      picks: new Map([
        ...picks,
        ...alone.map((arm) => [`${arm}.pose`, "planted"] as const),
      ]),
    };
  };

  const settleArm = (group: string, flat: Flat, placing: Placing) => {
    const has = (names: readonly string[]) =>
      names.some((name) => flat.numbers.has(`${group}.${name}`));

    const push = (names: readonly string[]) => {
      letGoNames(
        names
          .filter((name) => !flat.numbers.has(`${group}.${name}`))
          .map((name) => `${group}.${name}`),
        wayOut(placing.ease)
      );
    };

    if (flat.picks.has(`${group}.pose`)) {
      push([...placeArm, ...jointArm, "paw_deg"]);
    } else if (has(["target_mm", "plant"])) {
      push([...jointArm, "paw_deg"]);

      world = {
        ...world,
        picks: world.picks.filter(
          ({ name, priority }) =>
            name !== `${group}.pose` || priority !== placing.priority
        ),
      };

      const target = `${group}.target_mm`;
      const rest = numbersOf(controlAt(target)?.rest ?? null);

      if (!has(["target_mm"]) && !isStanding(target) && rest !== undefined) {
        putNumbers(target, rest, placing);
      }
    } else if (has(jointArm)) {
      push([...placeArm, "pose"]);
    }
  };

  const apply = (flat: Flat, placing: Placing) => {
    if (placing.mode === "release") {
      letGoNames(flatNames(flat), placing.ease);

      return;
    }

    if (placing.mode === "override") {
      settleArm("arms.left", flat, placing);
      settleArm("arms.right", flat, placing);
    }

    for (const [name, given] of flat.numbers) {
      putNumbers(name, given, placing);
    }

    for (const [name, value] of flat.picks) {
      putPick(name, value, placing);
    }
  };

  const keep = (id: number) => {
    const end = onAir ? now + policy.ttl_on_air_ms : null;

    world = {
      ...world,
      holds: world.holds.map((hold) =>
        hold.script === id && !hold.leaving
          ? { ...hold, script: 0, until: hold.until ?? end }
          : hold
      ),
      picks: world.picks.map((pick) =>
        pick.script === id && pick.goneAt === null
          ? { ...pick, script: 0, until: pick.until ?? end }
          : pick
      ),
    };
  };

  const runScript = () => {
    while (world.script !== null) {
      const { script } = world;
      const step = script.steps[script.next];

      if (step === undefined) {
        if (script.ends > now) {
          return;
        }

        world = { ...world, script: null };

        if (script.hold) {
          keep(script.id);
        } else {
          letGo(({ script: owner }) => owner === script.id, policy.ease_ms);
        }

        return;
      }

      if (script.start + step.at > now) {
        return;
      }

      world = { ...world, script: { ...script, next: script.next + 1 } };
      letGoNames(step.release, step.out);

      apply(step.flat, {
        mode: step.mode,
        ease: step.ease,
        until: step.ttl === undefined ? null : now + step.ttl,
        script: script.id,
        overVoice: script.overVoice,
        priority: script.priority,
      });
    }
  };

  const happen = () => {
    listen();

    world = {
      ...world,
      holds: world.holds.map((hold) =>
        hold.until !== null && hold.until <= now ? leave(hold, hold.out) : hold
      ),
      picks: world.picks.map((pick) =>
        pick.until !== null && pick.until <= now ? drop(pick, pick.out) : pick
      ),
    };

    runScript();

    world = {
      ...world,
      holds: world.holds.filter(
        (hold) => !hold.leaving || now < endOf(hold.weight)
      ),
      picks: world.picks.filter(
        ({ goneAt }) => goneAt === null || now < goneAt
      ),
    };
  };

  const nextEvent = () => {
    const { script } = world;
    const step = script?.steps[script.next];

    const due = () => {
      if (script === null) {
        return Infinity;
      }

      return step === undefined ? script.ends : script.start + step.at;
    };

    return Math.min(
      ...world.holds.map((hold) =>
        hold.leaving ? Infinity : (hold.until ?? Infinity)
      ),
      ...world.picks.map(({ until }) => until ?? Infinity),
      due(),
      voice && level === 0 ? voiceUntil : Infinity
    );
  };

  const advance = (ms: number) =>
    Effect.sync(() => {
      const end = now + ms;

      while (now < end) {
        now = Math.min(Math.max(nextEvent(), now), end);
        happen();
      }

      happen();
    });

  const rangeOf = (name: string, index: number): readonly [number, number] => {
    const control = controlAt(name);

    if (control === undefined) {
      return [-Infinity, Infinity];
    }

    const mix = sample(air, now).value;
    const [low, high] = spanOf(control, index, false);
    const [safeLow, safeHigh] = spanOf(control, index, true);

    return [low + (safeLow - low) * mix, high + (safeHigh - high) * mix];
  };

  const seen = (hold: Hold) =>
    sample(hold.weight, now).value *
    (ownerOf(hold.name) === "speech" && !hold.overVoice
      ? sample(gate, now).value
      : 1);

  const heldAt = (name: string, base: Numbers): Numbers => {
    const holds = world.holds
      .filter((hold) => hold.name === name)
      .toSorted((a, b) => a.priority - b.priority);

    if (holds.length === 0) {
      return base;
    }

    return base.map((under_, index) => {
      const [low, high] = rangeOf(name, index);

      const valueOf = (hold: Hold) =>
        sample(hold.values[index] ?? still(under_), now).value;

      const held = holds
        .filter(({ additive }) => !additive)
        .reduce(
          (value, hold) =>
            value +
            (Math.min(Math.max(valueOf(hold), low), high) - value) * seen(hold),
          under_
        );

      const added = holds
        .filter(({ additive }) => additive)
        .reduce(
          (sum, hold) =>
            sum +
            Math.min(
              Math.max(valueOf(hold) * seen(hold), low - high),
              high - low
            ),
          0
        );

      return Math.min(
        Math.max(held + added, Math.min(low, under_)),
        Math.max(high, under_)
      );
    });
  };

  const numberAt = (name: string, base: Numbers): Numbers => {
    const shown =
      statusOfName(name) === "works_today" ? 1 : 1 - sample(air, now).value;

    return shown === 0
      ? base
      : heldAt(name, base).map((value, index) => {
          const own = base[index] ?? 0;

          return shown === 1 ? value : own + (value - own) * shown;
        });
  };

  const scalar = (name: string, base: number) =>
    numberAt(name, [base])[0] ?? base;

  const spoken = new Map([
    ["mouth.jaw_open", 0.28],
    ["mouth.viseme_aa", 0.6],
  ]);

  const mouthNow = () => {
    const gain = scalar("mouth.voice_lipsync_gain", 1);

    const raw = speechNames.map((name) => {
      const base = Math.min(1, (spoken.get(name) ?? 0) * level * gain);

      return Math.min(1, Math.max(0, scalar(name, base)));
    });

    const spent = raw.reduce((sum, value) => sum + value, 0);

    return raw.map((value) => (spent > 1 ? value / spent : value));
  };

  const topPick = (name: string): Json => {
    const [top] = world.picks
      .filter((pick) => pick.name === name && pick.goneAt === null)
      .toSorted((a, b) => b.priority - a.priority);

    return top?.value ?? null;
  };

  const followers = (): ReadonlyMap<string, number> => {
    const lead = (name: string, names: readonly string[]) => {
      const [rest = 0] = numbersOf(controlAt(name)?.rest ?? null) ?? [];
      const own = scalar(name, rest);

      return names.map((side) => [side, scalar(side, own)] as const);
    };

    const pairs = sidePairs.flatMap(([both, left, right]) => {
      const own = scalar(both, 0);
      const [l = own] = heldAt(left, [own]);
      const [r = own] = heldAt(right, [own]);

      return Math.abs(l - r) < 1e-6
        ? ([
            [both, l],
            [left, l],
            [right, l],
          ] as const)
        : ([
            [both, own],
            [left, scalar(left, own)],
            [right, scalar(right, own)],
          ] as const);
    });

    return new Map([
      ...pairs,
      ...lead("eyes.pupil", ["eyes.pupil_l", "eyes.pupil_r"]),
      ...["arms.left", "arms.right"].flatMap((arm) =>
        lead(
          `${arm}.curl`,
          ["index", "middle", "ring", "pinky"].map((name) => `${arm}.${name}`)
        )
      ),
    ]);
  };

  const values = (): Readonly<Record<string, Json>> => {
    const led = followers();
    const mouth = mouthNow();
    const [, , , , , press = 0, push = 0] = mouth;
    const sealed = Math.min(1, (press + push) / 0.5);

    const numbers = numberControls.map(({ path, rest }) => {
      const index = speechNames.indexOf(path);

      if (index !== -1) {
        return [path, mouth[index] ?? 0] as const;
      }

      const follows = led.get(path);

      if (follows !== undefined) {
        // A shared channel can have a tighter air range than either side.
        const [low, high] = rangeOf(path, 0);
        return [path, Math.min(high, Math.max(low, follows))] as const;
      }

      const given = numberAt(path, numbersOf(rest) ?? [0]);
      const [first = 0] = given;

      if (["muzzle.upper_lip_lift", "muzzle.chin_drop"].includes(path)) {
        return [path, first * (1 - sealed)] as const;
      }

      return [path, given.length === 1 ? first : given] as const;
    });

    return Object.fromEntries([
      ...numbers,
      ...pickNames.map((name) => [name, topPick(name)] as const),
    ]);
  };

  const modeOf = ({ leaving, additive }: Hold) => {
    if (leaving) {
      return "release" as const;
    }

    return additive ? ("additive" as const) : ("override" as const);
  };

  const heldNow = (): readonly (typeof Held.Type)[] => [
    ...world.holds.map((hold) => ({
      control: hold.name,
      mode: modeOf(hold),
      priority: hold.priority,
      value: hold.values.map(({ to }) => String(to)).join(", "),
      weight: sample(hold.weight, now).value,
      ends_ms: hold.leaving || hold.until === null ? null : hold.until - now,
      by_script: hold.script !== 0,
    })),
    ...world.picks.map((pick) => ({
      control: pick.name,
      mode: pick.goneAt === null ? ("override" as const) : ("release" as const),
      priority: pick.priority,
      value: Predicate.isString(pick.value)
        ? pick.value
        : JSON.stringify(pick.value),
      weight: sample(pick.weight, now).value,
      ends_ms: pick.until === null ? null : pick.until - now,
      by_script: pick.script !== 0,
    })),
  ];

  const receipt = (
    fields: Partial<typeof Receipt.Type> = {}
  ): typeof Receipt.Type => ({
    server: "puppet",
    revision: world.revision,
    controls: [],
    clamped: [],
    not_drawn: [],
    settles_ms: 0,
    ends_ms: null,
    on_air: onAir,
    notes: [],
    drawn: true,
    unsupported: [],
    ...fields,
  });

  const commit = () => {
    world = { ...world, revision: world.revision + 1 };
  };

  const check = (revision: number | undefined) => {
    if (now < world.panicUntil) {
      return Effect.fail(
        PanicHold.for(`New holds wait ${world.panicUntil - now} ms more`)
      );
    }

    return revision === undefined || revision === world.revision
      ? Effect.void
      : Effect.fail(RevisionConflict.between(revision, world.revision));
  };

  const permit = Effect.fnUntraced(function* permit(
    names: readonly string[],
    takesVoice: boolean,
    program: boolean
  ) {
    const guarded = ownedBy(names, "program");
    const speech = ownedBy(names, "speech");

    if (onAir && !program && guarded.length > 0) {
      return yield* OnAirGuarded.on(guarded);
    }

    if (voice && !takesVoice && speech.length > 0) {
      return yield* LipsyncGuarded.on(speech);
    }

    return speech.length > 0;
  });

  const reachNotes = ({ numbers }: Flat): readonly string[] =>
    (["left", "right"] as const).flatMap((side) => {
      const target = numbers.get(`arms.${side}.target_mm`);
      const plant = numbers.get(`arms.${side}.plant`)?.[0] ?? 0;

      if (!isPoint(target)) {
        return [];
      }

      const miss =
        lengthOf(subtract(target, shoulderOf(side))) -
        longestReach -
        plant * padLength;

      return miss > 0.25
        ? [
            `the ${side} hand ends ${miss.toFixed(1)} mm short: it is out of reach`,
          ]
        : [];
    });

  const waitingNotes = (waiting: readonly unknown[]) =>
    onAir && waiting.length > 0
      ? ["what isn't ready is kept off him while he is on air"]
      : [];

  const maskNotes = (names: readonly string[], priority: number) => {
    const masked = names.filter((name) =>
      [
        ...world.holds.filter(({ leaving, additive }) => !leaving && !additive),
        ...world.picks.filter(({ goneAt }) => goneAt === null),
      ].some((held) => held.name === name && held.priority > priority)
    );

    return masked.length === 0
      ? []
      : [`held at a higher priority, so yours waits: ${listed(masked)}`];
  };

  const set = Effect.fnUntraced(function* set(
    asked: typeof PuppetSetRequest.Type
  ): Effect.fn.Return<typeof Receipt.Type, RatcamFailure> {
    calls.push("puppet.set");
    listen();
    const input = asked;
    const patch = yield* openOut(input.patch);

    if (flatNames(patch).length === 0) {
      return yield* emptyPatch;
    }

    const drag = input.live ?? false;
    const mode = input.mode ?? "override";
    const priority = input.priority ?? defaultPriority;

    if (mode === "release") {
      const names = flatNames(patch);

      const { ease, notes } = wayHome(
        input.ease_ms ?? (drag ? 0 : undefined),
        onAir
      );

      letGoNames(names, ease);
      const settles = homeIn(names, ease);
      happen();
      commit();

      return receipt({ controls: names, settles_ms: settles, notes });
    }

    const opened = plants(patch);
    const names = flatNames(opened);
    const eased = easeFor({ asked: input.ease_ms, drag, onAir, names });

    yield* check(input.if_revision);

    const speech = yield* permit(
      names,
      input.override_lipsync ?? false,
      input.allow_program_change ?? false
    );

    const overVoice = speech && input.override_lipsync === true;

    const { flat, clamped } = clampFlat(opened, {
      onAir,
      additive: mode === "additive",
    });

    const { ttl, notes } = ttlFor({
      asked: input.ttl_ms,
      drag,
      onAir,
      overVoice,
    });

    const masked = maskNotes(names, priority);
    const waiting = notDrawn(flat, onAir);

    apply(flat, {
      mode,
      ease: eased.ease,
      until: ttl === undefined ? null : now + ttl,
      script: 0,
      overVoice,
      priority,
    });

    happen();
    commit();

    return receipt({
      controls: names,
      clamped,
      not_drawn: waiting,
      settles_ms: longest(flat, eased.ease),
      ends_ms: ttl ?? null,
      notes: [
        ...eased.notes,
        ...notes,
        ...(speech && !overVoice
          ? ["the mouth goes back to his voice whenever he talks"]
          : []),
        ...waitingNotes(waiting),
        ...masked,
        ...reachNotes(flat),
      ],
    });
  });

  const selected = Effect.fnUntraced(function* selected(
    names: readonly string[]
  ) {
    const unknown = names.filter(
      (name) => !controlNames.some((control) => under(control, name))
    );

    if (unknown.length > 0) {
      return yield* RatcamRejected.because(
        "puppet.release",
        "not_found",
        `no control named ${unknown.join(", ")}`,
        `did you mean ${unknown.flatMap((name) => nearest(name, controlNames)).join(" or ")}?`
      );
    }

    return names;
  });

  const planStep = Effect.fnUntraced(function* planStep(
    step: (typeof PuppetChoreography.Type)["steps"][number],
    {
      override_lipsync: takesVoice = false,
      allow_program_change: program,
    }: {
      readonly override_lipsync?: boolean;
      readonly allow_program_change?: boolean;
    },
    placed: boolean
  ) {
    const patch = yield* openOut(step.patch ?? {});
    const opened = placed ? patch : plants(patch);
    const names = flatNames(opened);
    const release = yield* selected(step.release ?? []);
    const mode = step.mode ?? "override";

    if (names.length === 0 && release.length === 0) {
      return yield* InvalidPose.because(
        [],
        `The beat at ${step.at_ms} ms does nothing. It neither moves nor releases a control. Fix: give it a \`pose\` or a \`release\`.`
      );
    }

    const speech = yield* permit(names, true, program ?? false);

    const { flat, clamped } = clampFlat(opened, {
      onAir,
      additive: mode === "additive",
    });

    const { ease: out } = wayHome(step.ease_ms, onAir);

    const { ease } =
      mode === "release"
        ? { ease: out }
        : easeFor({ asked: step.ease_ms, drag: false, onAir, names });

    const { ttl } =
      speech && takesVoice
        ? ttlFor({ asked: step.ttl_ms, drag: false, onAir, overVoice: true })
        : { ttl: step.ttl_ms };

    return {
      names,
      clamped,
      waiting: notDrawn(flat, onAir),
      speech: speech && mode !== "release",
      notes: reachNotes(flat),
      step: { at: step.at_ms, ease, out, mode, flat, release, ttl },
    };
  });

  const choreograph = Effect.fnUntraced(function* choreograph(
    input: typeof PuppetChoreography.Type
  ): Effect.fn.Return<typeof Receipt.Type, RatcamFailure> {
    calls.push("puppet.choreograph");
    listen();
    yield* check(input.if_revision);

    const placedBefore = (index: number) =>
      input.steps
        .slice(0, index)
        .some(({ patch }) =>
          [patch?.arms?.left, patch?.arms?.right].some(
            (arm) => arm?.target_mm !== undefined
          )
        );

    const prepared = yield* Effect.forEach(input.steps, (step, index) =>
      planStep(step, input, placedBefore(index))
    );

    const steps = prepared
      .map(({ step }) => step)
      .toSorted((a, b) => a.at - b.at);

    const long = Math.max(
      ...steps.map(({ at, ease, out, flat }) =>
        Math.max(at + longest(flat, ease), at + out)
      )
    );

    if (onAir && long > policy.script_max_on_air_ms) {
      return yield* InvalidPose.because(
        [],
        `The routine runs ${long} ms. On air the most is ${policy.script_max_on_air_ms}. Fix: split it, and send the next part when this one ends.`
      );
    }

    const controlsMoved = [
      ...new Set(prepared.flatMap(({ names }) => names)),
    ].toSorted();

    const { script: old } = world;

    if (old !== null) {
      letGo(({ script }) => script === old.id, policy.ease_ms);
    }

    scripts += 1;

    world = {
      ...world,
      script: {
        id: scripts,
        start: now,
        ends: now + long,
        next: 0,
        steps,
        hold: input.hold ?? false,
        overVoice: input.override_lipsync ?? false,
        priority: input.priority ?? defaultPriority,
      },
    };

    const waiting = [
      ...new Map(
        prepared.flatMap((step) =>
          step.waiting.map((item) => [item.control, item] as const)
        )
      ).values(),
    ].toSorted((a, b) => a.control.localeCompare(b.control));

    happen();
    commit();

    return receipt({
      controls: controlsMoved,
      clamped: prepared.flatMap(({ clamped }) => clamped),
      not_drawn: waiting,
      settles_ms: long,
      ends_ms: input.hold === true ? null : long,
      notes: [
        ...(prepared.some(({ speech }) => speech)
          ? [
              input.override_lipsync === true
                ? "this script takes the mouth off his voice"
                : "the mouth steps give way whenever he talks",
            ]
          : []),
        ...prepared.flatMap(({ notes }, index) =>
          notes.map((note) => `step ${index}: ${note}`)
        ),
      ],
    });
  });

  const release = Effect.fnUntraced(function* release({
    controls: wanted = ["all"],
    ease_ms: asked,
  }: typeof PuppetRelease.Type) {
    calls.push("puppet.release");
    const { ease, notes } = wayHome(asked, onAir);
    const names = yield* selected(wanted);
    const before = heldNow().map(({ control }) => control);

    if (names.includes("all")) {
      world = { ...world, script: null };
    }

    letGoNames(names, ease);
    const settles = homeIn(names, ease);
    happen();
    commit();

    return receipt({
      controls: before.filter((name) =>
        names.some((group) => under(name, group))
      ),
      settles_ms: settles,
      notes,
    });
  });

  const reset = ({ ease_ms: asked }: typeof PuppetReset.Type) =>
    Effect.sync(() => {
      calls.push("puppet.reset");
      const { ease, notes } = wayHome(asked, onAir);

      world =
        ease === 0
          ? { ...world, script: null, holds: [], picks: [] }
          : { ...world, script: null };

      letGoNames(["all"], ease);
      commit();

      return receipt({ settles_ms: homeIn(["all"], ease), notes });
    });

  const panicReset = Effect.sync(() => {
    calls.push("puppet.panic_reset");
    world = { ...world, script: null };
    letGoNames(["all"], policy.panic_ease_ms, true);
    commit();

    world = {
      ...world,
      panics: world.panics + 1,
      panicUntil: now + policy.panic_hold_ms,
    };

    return receipt({
      settles_ms: policy.panic_ease_ms,
      notes: [
        `everything is going back to live; new holds wait ${policy.panic_hold_ms} ms`,
      ],
    });
  });

  const state = (_query: typeof PuppetStateQuery.Type) =>
    Effect.sync((): typeof PuppetState.Type => {
      calls.push("puppet.state");
      listen();
      const { script } = world;

      return {
        server: "puppet",
        revision: world.revision,
        clock_ms: now,
        on_air: onAir,
        voice,
        panic_ms: Math.max(0, world.panicUntil - now),
        held: heldNow(),
        script:
          script === null
            ? null
            : {
                steps: script.steps.length,
                next: script.next,
                elapsed_ms: now - script.start,
                ends_ms: Math.max(0, script.ends - now),
              },
        rig: true,
        drawn: true,
      };
    });

  const status = Effect.sync((): typeof LiveStatus.Type => {
    calls.push("live.status");
    listen();

    return {
      running: onAir,
      on_air: onAir,
      viewers: onAir ? 1 : 0,
      fps: 30,
      fps_target: 30,
      width: 1280,
      height: 720,
      voice,
      voice_level: level,
      idle: live.idle ?? true,
      acting: live.acting ?? true,
    };
  });

  const wear = (ids: readonly string[], removed: readonly string[] = []) => {
    world = { ...world, worn: ids };

    return { worn: ids, removed, warnings: [] };
  };

  const equip = ({ id }: typeof FitEquip.Type) =>
    Effect.sync(() => {
      calls.push("fit.equip");

      return wear([...new Set([...world.worn, id])]);
    });

  const unequip = Effect.fnUntraced(function* unequip({
    id,
  }: {
    readonly id: string;
  }) {
    calls.push("fit.unequip");

    if (!world.worn.includes(id)) {
      return yield* RatcamRejected.because(
        "fit.unequip",
        "not_found",
        `${id} isn't worn`,
        "state.dump lists worn items"
      );
    }

    return wear(
      world.worn.filter((item) => item !== id),
      [id]
    );
  });

  const outfit = Effect.fnUntraced(function* outfit({
    name,
  }: {
    readonly name: string;
  }) {
    calls.push("outfit.load");
    const items = outfits[name];

    if (items === undefined) {
      return yield* RatcamRejected.because(
        "outfit.load",
        "not_found",
        `no outfit ${name}`,
        `outfits: ${Object.keys(outfits).join(", ")}`
      );
    }

    return wear(
      items,
      world.worn.filter((id) => !items.includes(id))
    );
  });

  const note = (method: string) =>
    Effect.sync(() => {
      calls.push(method);
    });

  const liveSet = Effect.fnUntraced(function* liveSet(
    input: typeof LiveSet.Type
  ) {
    calls.push("live.set");
    live = { ...live, ...input };

    return yield* status;
  });

  const runCommand = (
    item: typeof BatchCommand.Type
  ): Effect.Effect<unknown, RatcamFailure> =>
    Match.value(item).pipe(
      Match.when({ command: "puppet.set" }, ({ params }) => set(params)),
      Match.when({ command: "puppet.release" }, ({ params }) =>
        release(params)
      ),
      Match.when({ command: "puppet.choreograph" }, ({ params }) =>
        choreograph(params)
      ),
      Match.when({ command: "live.set" }, ({ params }) => liveSet(params)),
      Match.when({ command: "fit.equip" }, ({ params }) => equip(params)),
      Match.when({ command: "fit.unequip" }, ({ params }) => unequip(params)),
      Match.when({ command: "outfit.load" }, ({ params }) => outfit(params)),
      Match.orElse(({ command }) => note(command))
    );

  const encodeResult = Schema.decodeUnknownEffect(Schema.Json);

  const batch = Effect.fnUntraced(function* batch({
    commands,
  }: typeof Batch.Type) {
    const saved = { world, live };

    const results = yield* Effect.forEach(commands, (item) =>
      runCommand(item).pipe(
        Effect.flatMap((result) =>
          encodeResult(result ?? null).pipe(Effect.orDie)
        )
      )
    ).pipe(
      Effect.tapError(() =>
        Effect.sync(() => {
          ({ world, live } = saved);
        })
      )
    );

    return { results };
  });

  const driver = RatcamDriver.of({
    schema: Effect.sync(() => ({
      server: "puppet" as const,
      surface: 1,
      controls: controls.map((control) => ({
        ...control,
        status: statusOfName(control.path),
        on_air_cleared: !simulatedPolicy.not_cleared_for_air.includes(control.path),
        supported: true,
      })),
      policy: simulatedPolicy,
      arm_poses: armPoses.map(name => ({ name, min_ease_ms: poseSettleMs[name] })),
    })),
    state,
    status,
    set,
    release,
    reset,
    panicReset,
    choreograph,
    liveSet,
    expression: Effect.fn("FakeRat.expression")(() => note("expression.apply")),
    gaze: Effect.fn("FakeRat.gaze")(() => note("gaze.target")),
    gesture: Effect.fn("FakeRat.gesture")(() => note("gesture.play")),
    gestureRelease: note("gesture.release"),
    equip,
    unequip,
    outfit,
    snapshot: Effect.fn("FakeRat.snapshot")(
      ({ name, width = 800, height = 800 }) =>
        Effect.sync(() => {
          calls.push("snapshot.render");

          return { path: `simulated/${name}.png`, width, height };
        })
    ),
    batch,
    wait: advance,
  });

  setAir(startsOnAir);

  return {
    driver,
    calls,
    advance,
    sample: Effect.sync(values),
    speak: (next: number) =>
      Effect.sync(() => {
        level = Math.min(Math.max(next, 0), 1);
        listen();
      }),
    goOnAir: (next: boolean) =>
      Effect.sync(() => {
        setAir(next);
      }),
    look: Effect.sync(() => ({ now, worn: world.worn, live })),
    layer: Layer.succeed(RatcamDriver, driver),
  };
};

export type FakeRat = ReturnType<typeof makeFakeRat>;
