import { EventEmitter, once } from "node:events";
import { request } from "node:http";
import { expect, it } from "@effect/vitest";
import { Effect, Schema } from "effect";
import { Endpoint } from "../src/rpc.js";
import { timingCues } from "../src/timing-cues.js";
import { serveTiming, timingCommand } from "../src/timing-server.js";
import { eye, line, planTiming, robot, sliders, Timing, Words } from "../src/timing.js";

it("matches the sketch's word index, landing and travel in milliseconds", () => {
  // Rows recorded from make(settings), not from the player.
  const rows = [
    [eye, 2, "4:1150:360 7:2950:360 11:5350:360 13:7300:360", "4:1070:300 11:5270:300 13:7220:300"],
    [{ ...robot, moveMs: 900, handFromWordMs: -400, headFromHandMs: 300, stillBeforeMs: 550 },
      11, "4:750:750 7:2550:900 11:4950:900 13:6900:900", "4:1050:720 7:2850:720 11:5250:720 13:7200:720"],
  ] as const;
  const times = (moves: readonly { w: number; t: number; d: number }[]) => moves.map(m =>
    `${m.w}:${Math.round(m.t * 1000)}:${Math.round(m.d * 1000)}`).join(" ");
  for (const [settings, dropped, hands, head] of rows) {
    const result = planTiming(settings);
    expect([result.dropped, times(result.hands), times(result.head)]).toEqual([dropped, hands, head]);
  }
  expect(planTiming(robot).hands).toHaveLength(line.length);
});

it("reserves both sides of a gesture and keeps the strongest word", () => {
  for (const wordShare of [0.05, 0.4, 0.6, 1]) {
    for (const headFromHandMs of [-300, 0, 300]) {
      for (const stillBeforeMs of [50, 250, 1000]) {
        const { hands, head } = planTiming({ ...robot, wordShare, headFromHandMs, stillBeforeMs });
        expect(hands.some(m => m.w === 4)).toBe(true);
        let end = -Infinity;
        for (const [i, hand] of hands.entries()) {
          expect(hand.h).toBe(i % 2);
          const pair = [hand, ...head.filter(m => m.w === hand.w)];
          const start = Math.min(...pair.map(m => m.t - m.d));
          expect(start - end).toBeGreaterThanOrEqual(stillBeforeMs / 1000 - 1e-9);
          end = Math.max(...pair.map(m => m.t));
        }
      }
    }
  }
});

it("checks the slider steps, ranges, format and ordered words", () => {
  const valid = Schema.is(Timing);
  expect(valid(eye)).toBe(true);
  expect(valid({ ...robot, format: "other" })).toBe(false);
  for (const [key, { min, max, step }] of Object.entries(sliders)) {
    for (const value of [min, max]) expect(valid({ ...robot, [key]: value })).toBe(true);
    for (const value of [min - step, max + step, min + step / 2]) expect(valid({ ...robot, [key]: value })).toBe(false);
  }
  expect(Schema.is(Words)(line)).toBe(true);
  expect(Schema.is(Words)(line.toReversed())).toBe(false);
  expect(Schema.is(Words)([{ word: "Hi", start: 1, weight: 2 }])).toBe(false);
});

it("only cues bounded rig moves, respects voice and finishes at rest", () => {
  for (const settings of [robot, eye, { ...robot, moveMs: 100, handFromWordMs: -400 }]) {
    const plan = planTiming(settings);
    const cues = timingCues(plan, line, false);
    expect(cues.some(c => c.params.jaw_open)).toBe(true);
    expect(timingCues(plan, line, true).every(c => !("jaw_open" in c.params))).toBe(true);
    expect(cues.every(c => c.command === "rig.set" && Object.entries(c.params).every(([key, v]) => {
      if (key === "head_yaw") return Math.abs(v) <= 10;
      if (key.endsWith("raise")) return v >= 0 && v <= 0.75;
      if (key.endsWith("curl") || key === "jaw_open") return v >= 0 && v <= 1;
      return Math.abs(v) <= 1;
    }))).toBe(true);
    expect(Object.values(cues.at(-1)?.params ?? {}).filter(v => v === 0)).toHaveLength(12);
  }
});

it("keeps the wide crown gesture on time through jitter at 30 fps, even at 100 ms", () => {
  for (const preset of [robot, eye]) {
    for (const moveMs of [preset.moveMs, 100]) {
      const plan = planTiming({ ...preset, moveMs });
      const cues = timingCues(plan, line, false);
      expect(cues[0]?.t).toBe(0);
      // Each tick gets precisely one new sample, even when early or late.
      for (const [frame, cue] of cues.entries()) {
        if (frame === 0) continue;
        expect(cue.t).toBeGreaterThan((frame - 1) / 30 + 0.01);
        expect(cue.t).toBeLessThan(frame / 30 - 0.01);
      }
      const crown = plan.hands.find(m => m.w === 4);
      if (!crown || crown.h !== 0) throw new Error("Expected his left paw on crown");
      const landing = Math.ceil(crown.t * 30);
      let drawn = 0;
      const positions = cues.map(({ params }) => {
        const rig: Record<string, number> = params;
        drawn += ((rig.arm_l_out ?? 0) - drawn) * (1 - Math.exp(-14 / 30));
        return drawn;
      });
      const atWord = positions[landing] ?? 0;
      expect(atWord).toBeGreaterThan(0.35);
      const departure = Math.floor((crown.t - crown.d) * 30);
      expect(atWord - (positions[departure] ?? 0)).toBeGreaterThan(0.5);
      expect(atWord).toBeCloseTo(positions[landing + 8] ?? 0, 2);
      if (preset === robot && moveMs === 100) {
        // The same paw has to come all the way back for the next “a”.
        const back = plan.hands.find(m => m.h === crown.h && m.t > crown.t);
        if (!back) throw new Error("Expected a return after crown");
        const frame = Math.round(back.t * 30);
        expect(positions[frame + 1]).toBeCloseTo(positions[frame + 8] ?? 0, 2);
      }
      expect(positions.at(-1)).toBeCloseTo(0, 2);
    }
  }
});

it("gives the open sweep only to the first heaviest word, on either paw", () => {
  const words = [0.2, 1, 1, 0.5].map((weight, i) => ({ word: "Hi", start: i + 1, weight }));
  const cues = timingCues(planTiming(robot, words), words, false);
  function held(frame: number): Record<string, number> {
    return cues[frame]?.params ?? {};
  }
  expect(held(36).arm_l_raise).toBeLessThan(0.4);
  expect(held(66).arm_r_raise).toBeGreaterThan(0.6);
  expect(held(66).arm_r_out).toBeGreaterThan(0.85);
  expect(held(66).paw_r_curl).toBe(0);
  expect(held(96).arm_l_raise).toBeLessThan(0.4);
  expect(held(126).arm_r_raise).toBeLessThan(0.4);
});

it("settles only in a long gap on that paw and preserves both landings", () => {
  function sweep(end: number) {
    const words = [1, 2, end].map((start, i) => ({ word: "Hi", start, weight: i ? 0.5 : 1 }));
    const plan = planTiming(robot, words);
    const cues = timingCues(plan, words, false);
    expect(plan.hands).toHaveLength(3);
    let drawn = 0;
    return cues.map(({ params }) => {
      const rig: Record<string, number> = params;
      drawn += ((rig.arm_l_raise ?? 0) - drawn) * (1 - Math.exp(-14 / 30));
      return drawn;
    });
  }
  // A sink ends at 2.8. The next left stroke starts at 2.7 or 3.5.
  const tight = sweep(3.2), roomy = sweep(4);
  expect(roomy.slice(0, 55)).toEqual(tight.slice(0, 55));
  expect(tight[81]).toBeCloseTo(0.64, 2);
  expect(roomy[84]).toBeCloseTo(0.1, 2);
  expect(roomy[105]).toBeCloseTo(0.1, 2);
  expect(roomy[120]).toBeCloseTo(tight[96] ?? 0, 2);

  // The last sweep must hold until the final fade at 2.3, not sink at 1.9.
  const words = [{ word: "Hi", start: 1.1, weight: 1 }];
  const last = timingCues(planTiming(robot, words), words, false);
  expect(last[68]?.params).toMatchObject({ arm_l_raise: 0.64, arm_l_out: 0.94 });
});

it("starts a clipped head turn at rest without delaying its landing", () => {
  const words = [{ word: "Hi", start: 0.1, weight: 1 }];
  const plan = planTiming({ ...robot, headFromHandMs: -100 }, words);
  const cues = timingCues(plan, words, false);
  expect(plan.head[0]).toMatchObject({ t: 0.1, d: 0.3 });
  expect(cues[0]?.params.head_yaw).toBe(0);
  expect(cues[3]?.params.head_yaw).toBe(plan.head[0]?.to);
});

it("keeps timing local, treats words as text and rejects extra fields and observers", async () => {
  const denied = await Effect.runPromise(Effect.flip(timingCommand({
    endpoint: Endpoint.cases.Unix.make({ path: "/camera/td.sock" }),
    grant: "observe", mode: "live", simulate: false, timeoutMs: 100,
  }, [])));
  expect(denied.message).toContain("RATCAM_GRANT=perform");

  const { server, url } = await serveTiming({
    feed: "http://127.0.0.1:8787/",
    words: [{ word: "</script>hello", start: 1, weight: 1 }],
    play: async settings => planTiming(settings),
    rest: async () => {},
  });
  try {
    expect(server.address()).toMatchObject({ address: "127.0.0.1" });
    const page = await fetch(url);
    expect(page.headers.get("Cross-Origin-Resource-Policy")).toBe("same-origin");
    const html = await page.text();
    expect(html).toContain("\\u003c/script>hello");
    expect(html).not.toContain("</script>hello");
    const reply = await fetch(url + "/play", {
      method: "POST", headers: { Origin: url }, body: JSON.stringify({ ...eye, extra: 1 }),
    });
    expect(reply.status).toBe(400);
  } finally {
    server.close();
  }
});

it("leaves an unused, finished or already rested page alone on shutdown", async () => {
  for (const path of ["/plan", "/play", "/rest"]) {
    let rests = 0;
    const { close, url } = await serveTiming({
      feed: "http://127.0.0.1:8787/", words: line,
      play: async () => ({ ...planTiming(eye), duration: path === "/play" ? 0 : 9 }),
      rest: async () => { rests++; },
    });
    const post = (route: string) => fetch(url + route, {
      method: "POST", headers: { Origin: url }, body: JSON.stringify(eye),
    });
    try {
      if (path === "/rest") expect((await post("/play")).ok).toBe(true);
      expect((await post(path)).ok).toBe(true);
    } finally {
      await close();
    }
    expect(rests).toBe(path === "/rest" ? 1 : 0);
  }
});

it("queues shutdown rest after an in-flight play", async () => {
  const calls: string[] = [];
  const events = new EventEmitter();
  const { close, url } = await serveTiming({
    feed: "http://127.0.0.1:8787/", words: line,
    play: async () => {
      events.emit("started");
      await once(events, "finish");
      calls.push("play");
      return planTiming(eye);
    },
    rest: async () => { calls.push("rest"); },
  });
  const request = fetch(url + "/play", {
    method: "POST", headers: { Origin: url }, body: JSON.stringify(eye),
  }).catch(() => undefined); // Shutdown closes the HTTP connection.
  await once(events, "started");
  const closing = close();
  events.emit("finish");
  await Promise.all([closing, request]);
  expect(calls).toEqual(["play", "rest"]);
});

it("requires this host and this origin before the page can move the rat", async () => {
  let plays = 0;
  const { server, url } = await serveTiming({
    feed: "http://127.0.0.1:8787/", words: line,
    play: async settings => { plays++; return planTiming(settings); },
    rest: async () => { plays--; },
  });
  const host = new URL(url).host;
  const send = (headers: Record<string, string>, path = "/play") => new Promise((resolve, reject) => {
    request(url + path, { method: "POST", headers }, res => {
      res.resume();
      resolve(res.statusCode);
    }).on("error", reject).end(JSON.stringify(eye));
  });
  try {
    expect(await send({ host: "other.test", origin: url })).toBe(403);
    expect(await send({ host, origin: "https://other.test" })).toBe(403);
    expect(await send({ host })).toBe(403);
    expect(await send({ host, origin: url }, "/plan")).toBe(200);
    expect(plays).toBe(0);
    expect(await send({ host, origin: url })).toBe(200);
    expect(plays).toBe(1);
    expect(await send({ host, origin: url }, "/rest")).toBe(204);
    expect(plays).toBe(0);
  } finally {
    server.close();
  }
});
