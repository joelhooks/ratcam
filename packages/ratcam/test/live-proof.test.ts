import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import { expect, it } from "@effect/vitest";
import { Effect, Schema } from "effect";
import { directCall } from "./support/direct.js";
import { RigInspectOutput } from "../src/generated.js";

const binary = process.env.RATCAM_BIN ?? resolve(process.env.CARGO_TARGET_DIR ?? "../../target", "debug/ratcam");
const run = promisify(execFile);
const main = resolve("dist/main.js");
const output = resolve("../../out/ratcam-proof");
const hat = "hat.wizard";

async function sparePort() {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  server.close();
  await once(server, "close");
  if (!address || typeof address === "string") throw Error("No loopback port");
  return address.port;
}

async function equipOverMcp(env: NodeJS.ProcessEnv) {
  expect(await directCall(env, "ratcam__fit_equip", { id: hat, allowProgramChange: true })).toContain(hat);
}

if (!existsSync(binary)) console.warn("Skipping live hat proof: build ratcam-agent or set RATCAM_BIN");
it.live.runIf(existsSync(binary))("equips a wizard hat over code mode, direct MCP and the CLI", () =>
  Effect.promise(async () => {
    const catalogue = await run(binary, ["commands", "list", "--json"]);
    expect(JSON.parse(catalogue.stdout)).toEqual(JSON.parse(await readFile("../../docs/catalogue.json", "utf8")));
    const port = await sparePort();
    const dir = await mkdtemp(join(tmpdir(), "rat-"));
    const env = { XDG_RUNTIME_DIR: dir, HOME: dir, RATCAM_DATA: resolve("../../examples/data"), RATCAM_GRANT: "produce" };
    const feed = spawn(binary, ["live", "--port", String(port), "--fps", "12", "--size", "640x360"], { env, timeout: 45_000 });
    const stopped = once(feed, "close");
    const cli = (...args: string[]) => run(process.execPath, [main, ...args], { env, timeout: 10_000 });
    const inspect = Schema.decodeUnknownSync(Schema.fromJsonString(RigInspectOutput));
    async function picture(name: string) {
      const url = `http://127.0.0.1:${port}`;
      const status = Schema.decodeUnknownSync(Schema.Struct({ stats: Schema.Struct({ frames: Schema.Number }) }));
      const frames = async () => status(await (await fetch(`${url}/status`, { signal: AbortSignal.timeout(2000) })).json()).stats.frames;
      const ready = await frames() + 3;
      for (let n = 0; n < 80; n++) {
        if (await frames() >= ready) {
          const response = await fetch(`${url}/frame.jpg`, { signal: AbortSignal.timeout(2000) });
          expect(response.headers.get("content-type")).toBe("image/jpeg");
          await writeFile(join(output, `${name}.jpg`), new Uint8Array(await response.arrayBuffer()));
          return;
        }
        await delay(100);
      }
      throw Error("Feed stopped producing frames");
    }
    try {
      // Do not fetch anything until our own process confirms it bound this port.
      const ready = createInterface({ input: feed.stderr });
      let bound = false;
      for await (const line of ready) {
        if (line.includes(`http://127.0.0.1:${port}/`)) {
          bound = true;
          break;
        }
      }
      expect(bound).toBe(true);
      expect(existsSync(join(dir, "ratcam/td.sock"))).toBe(true);
      await mkdir(output, { recursive: true });
      await cli("fit.clear");
      await picture("before");
      const { stdout } = await cli("execute", `await puppet.equip("${hat}", {allowProgramChange:true}); return await tools.rig.inspect({});`);
      const scene = Schema.decodeUnknownSync(Schema.fromJsonString(Schema.Struct({ result: RigInspectOutput })))(stdout).result;
      const item = scene.items.find(i => i.id === hat);
      expect(item).toBeDefined();
      const top = scene.sockets.head_top?.pos[1];
      if (!item || top === undefined) throw Error("Missing hat or head socket");
      expect(item.min[1]).toBeLessThanOrEqual(top);
      expect(item.max[1]).toBeGreaterThan(top);
      await writeFile(join(output, "inspect.json"), JSON.stringify({ item, headTopY: top }));
      await picture("after");
      await expect(cli("execute", 'return await tools["live.call"]({})')).rejects.toMatchObject({ stderr: expect.stringMatching(/No capability named live\.call/) });
      await expect(cli("execute", "return await tools.rig.set({gaze_yaww:12})")).rejects.toMatchObject({ stderr: expect.stringContaining("gaze_yaww") });
      for (const equip of [() => equipOverMcp(env), () => cli("fit.equip", "--id", hat)]) {
        await cli("fit.clear");
        expect(inspect((await cli("rig.inspect")).stdout).items).toHaveLength(0);
        await equip();
        expect(inspect((await cli("rig.inspect")).stdout).items.map(i => i.id)).toContain(hat);
      }
    } finally {
      feed.kill();
      await stopped;
      await rm(dir, { recursive: true, force: true });
    }
  }), 55_000);
