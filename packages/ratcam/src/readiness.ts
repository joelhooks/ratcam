import { Schema } from "effect";
import { namesOf, type ControlInfo } from "./controls.js";
import { Readiness, armPoses } from "./puppet.js";

export const ControlReadiness = Schema.Struct({
  supported: Schema.Boolean,
  status: Schema.optionalKey(Readiness),
  on_air_cleared: Schema.optionalKey(Schema.Boolean),
});

const Row = Schema.Struct({ path: Schema.String, status: Schema.optionalKey(Readiness) });
export const WireSchema = Schema.Struct({
  surface: Schema.optionalKey(Schema.Finite),
  controls: Schema.Array(Row),
  choices: Schema.optionalKey(Schema.Array(Row)),
  policy: Schema.optionalKey(Schema.Struct({
    not_cleared_for_air: Schema.optionalKey(Schema.Array(Schema.String)),
  })),
  hand_poses: Schema.optionalKey(Schema.Array(Schema.Struct({
    name: Schema.Literals(armPoses), quickest_ms: Schema.Finite,
  }))),
});

// A missing policy is not a promise of clearance. The server still decides.
export function describeControls(reply: typeof WireSchema.Type) {
  const rows = new Map([...reply.controls, ...reply.choices ?? []].map(row => [row.path, row]));
  const denied = reply.policy?.not_cleared_for_air;
  return (control: ControlInfo) => {
    const names = namesOf(control);
    const row = rows.get(control.path) ?? (names.length === 1 ? rows.get(names[0] ?? control.path) : undefined);
    const status = row?.status;
    const info = { ...control, supported: !!row || names.some(name => rows.has(name)) };
    const ready = status === undefined ? info : { ...info, status };
    if (denied === undefined) return ready;
    return { ...ready, on_air_cleared: ![control.path, ...names].some(name => denied.includes(name)) };
  };
}
