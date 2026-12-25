export const policy = {
  ease_ms: 180,
  ease_min_on_air_ms: 60,
  ttl_on_air_ms: 8000,
  ttl_max_on_air_ms: 60_000,
  ttl_drag_ms: 2000,
  ttl_lipsync_ms: 3000,
  ttl_lipsync_max_ms: 10_000,
  voice_hang_ms: 600,
  panic_ease_ms: 120,
  panic_hold_ms: 1500,
  script_max_on_air_ms: 60_000,
} as const;

export const poseSettleMs = {
  planted: 467,
  lifted: 267,
  talking: 267,
  waving: 433,
} as const;

export const handHomeMs = poseSettleMs.planted;

export const voiceDuckMs = 60;

export const voiceReturnMs = 180;

export const airEaseMs = 250;

export type Owner = "free" | "speech" | "program";

export const ownerOf = (control: string): Owner => {
  const [group = ""] = control.split(".");

  if (group === "mouth") {
    return "speech";
  }

  return ["camera", "lighting", "stage"].includes(group) ? "program" : "free";
};

export const ownedBy = (names: readonly string[], owner: Owner) =>
  names.filter((name) => ownerOf(name) === owner);

interface EaseRequest {
  readonly asked: number | undefined;
  readonly drag: boolean;
  readonly onAir: boolean;
  readonly names: readonly string[];
}

export const easeFor = ({ asked, drag, onAir, names }: EaseRequest) => {
  const wanted = asked ?? (drag ? 0 : policy.ease_ms);
  const least = policy.ease_min_on_air_ms;

  if (
    !onAir ||
    wanted >= least ||
    names.every((name) => name.startsWith("eyes."))
  ) {
    return { ease: wanted, notes: [] };
  }

  return {
    ease: least,
    notes:
      asked === undefined ? [] : [`on air this takes at least ${least} ms`],
  };
};

export const wayHome = (asked: number | undefined, onAir: boolean) => {
  const ease = asked ?? policy.ease_ms;
  const least = policy.ease_min_on_air_ms;

  return onAir && ease < least
    ? { ease: least, notes: [`on air letting go takes at least ${least} ms`] }
    : { ease, notes: [] };
};

export const homeMs = (name: string, ease: number, onAir: boolean) => {
  const least = onAir ? Math.max(ease, policy.ease_min_on_air_ms) : ease;

  const isHand =
    /^arms\.(?:left|right)\.pose$/u.test(name) ||
    (onAir && name.endsWith(".nudge_mm"));

  return isHand ? Math.max(least, handHomeMs) : least;
};

interface TtlRequest {
  readonly asked: number | undefined;
  readonly drag: boolean;
  readonly onAir: boolean;
  readonly overVoice: boolean;
}

const ttlRule = ({ drag, onAir, overVoice }: TtlRequest) => {
  if (overVoice) {
    return {
      usual: policy.ttl_lipsync_ms,
      most: policy.ttl_lipsync_max_ms,
      why: "a hold on his mouth",
    };
  }

  if (drag) {
    return {
      usual: policy.ttl_drag_ms,
      most: onAir ? policy.ttl_max_on_air_ms : Infinity,
      why: "a drag",
    };
  }

  return onAir
    ? {
        usual: policy.ttl_on_air_ms,
        most: policy.ttl_max_on_air_ms,
        why: "a hold on air",
      }
    : { usual: undefined, most: Infinity, why: "" };
};

export const ttlFor = (request: TtlRequest) => {
  const { asked, drag } = request;
  const { usual, most, why } = ttlRule(request);
  const wanted = asked ?? usual;
  const ttl = wanted === undefined ? undefined : Math.min(wanted, most);

  return {
    ttl,
    notes:
      ttl === asked || drag ? [] : [`${why} ends by itself after ${ttl} ms`],
  };
};
