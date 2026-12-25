import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { expect } from "@effect/vitest";
import { Schema } from "effect";

const rpc = Schema.decodeUnknownSync(Schema.fromJsonString(Schema.Struct({
  id: Schema.Int, result: Schema.Json,
})));

export async function directCall(env: NodeJS.ProcessEnv, name: string, args: Schema.Json) {
  const child = spawn(process.execPath, ["dist/main.js", "mcp"], { env, timeout: 12_000 });
  const replies = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = (method: string, params: Schema.Json, id?: number) =>
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params, id }) + "\n");
  async function call(id: number, method: string, params: Schema.Json) {
    send(method, params, id);
    const reply = rpc((await replies.next()).value);
    expect(reply.id).toBe(id);
    return reply.result;
  }
  try {
    await call(1, "initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "proof", version: "1" } });
    send("notifications/initialized", {});
    return JSON.stringify(await call(2, "tools/call", { name, arguments: args }));
  } finally {
    child.kill();
  }
}
