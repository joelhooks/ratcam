import type { Vec3 } from "./puppet.js";

export type Point = typeof Vec3.Type;

export type Side = "left" | "right";

// Invented simulator geometry in millimetres, not measurements from a rig.
export const leftArm = {
  shoulder: [20, -10, 0],
  elbow: [20, -30, 0],
  wrist: [20, -30, 20],
  pad: [20, -30, 25],
} as const satisfies Record<string, Point>;

export const subtract = (a: Point, b: Point): Point => [
  a[0] - b[0],
  a[1] - b[1],
  a[2] - b[2],
];

export const lengthOf = ([x, y, z]: Point) => Math.hypot(x, y, z);

const upper = lengthOf(subtract(leftArm.elbow, leftArm.shoulder));

const fore = lengthOf(subtract(leftArm.wrist, leftArm.elbow));

const straight = 0.995;

export const longestReach = (upper + fore) * straight;

export const padLength = lengthOf(subtract(leftArm.pad, leftArm.wrist));

export const shoulderOf = (side: Side): Point => {
  const [x, y, z] = leftArm.shoulder;

  return side === "left" ? [x, y, z] : [-x, y, z];
};
