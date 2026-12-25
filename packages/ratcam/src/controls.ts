import { Option, Predicate, Schema, SchemaAST } from "effect";

import { ControlMeta, PuppetPatch, controlKey } from "./puppet.js";

export const Control = Schema.Struct({
  path: Schema.String,
  ...ControlMeta.fields,
});

export type ControlInfo = typeof Control.Type;

const decodeMeta = Schema.decodeUnknownOption(ControlMeta);

const walk = (ast: SchemaAST.AST, path: string): readonly ControlInfo[] => {
  const meta = decodeMeta(SchemaAST.resolveAt(controlKey)(ast));

  if (Option.isSome(meta)) {
    return [{ path, ...meta.value }];
  }

  return SchemaAST.isObjects(ast)
    ? ast.propertySignatures.flatMap(({ name, type }) =>
        walk(type, path === "" ? String(name) : `${path}.${String(name)}`)
      )
    : [];
};

export const controls: readonly ControlInfo[] = walk(PuppetPatch.ast, "");

const byPath = new Map(controls.map((control) => [control.path, control]));

export const controlAt = (path: string) => byPath.get(path);

export const namesOf = ({ path, names }: ControlInfo) => names ?? [path];

export const performerGroups = [
  "body", "eyes", "ears", "mouth", "muzzle", "expressions", "whiskers", "arms",
];

export const sidePairs = [
  ["eyes.blink", "eyes.blink_l", "eyes.blink_r"],
  ["eyes.squint", "eyes.squint_l", "eyes.squint_r"],
  ["ears.both.perk", "ears.left.perk", "ears.right.perk"],
  ["ears.both.back", "ears.left.back", "ears.right.back"],
  ["whiskers.fan", "whiskers.fan_l", "whiskers.fan_r"],
  ["whiskers.sweep", "whiskers.sweep_l", "whiskers.sweep_r"],
] as const;

export const controlNames: readonly string[] = [
  ...new Set(controls.flatMap(namesOf)),
];

export type Leaf = readonly [path: string, value: Schema.Json];

const isJson = Schema.is(Schema.Json);

export const leavesOf = (
  value: object,
  isLeaf: (path: string) => boolean,
  prefix = ""
): readonly Leaf[] =>
  Object.entries(value).flatMap(([key, child]): readonly Leaf[] => {
    const path = prefix === "" ? key : `${prefix}.${key}`;

    if (Predicate.isObject(child) && !Array.isArray(child) && !isLeaf(path)) {
      return leavesOf(child, isLeaf, path);
    }

    return isJson(child) ? [[path, child]] : [];
  });

export const patchLeaves = (patch: typeof PuppetPatch.Type) =>
  leavesOf(patch, (path) => byPath.has(path));

export const patchNames = (
  patch: typeof PuppetPatch.Type = {}
): readonly string[] => [
  ...new Set(
    patchLeaves(patch).flatMap(([path]) => {
      const control = controlAt(path);

      return control === undefined ? [] : namesOf(control);
    })
  ),
];

interface Tree {
  [key: string]: Schema.Json | Tree;
}

const isTree = (value: Schema.Json | Tree | undefined): value is Tree =>
  Predicate.isObject(value) && !Array.isArray(value);

export const nest = (leaves: readonly Leaf[]): Tree => {
  const root: Tree = {};

  for (const [path, value] of leaves) {
    const parts = path.split(".");
    const last = parts.pop() ?? path;
    let node = root;

    for (const part of parts) {
      const next = node[part];
      const child: Tree = isTree(next) ? next : {};
      node[part] = child;
      node = child;
    }

    node[last] = value;
  }

  return root;
};

export const under = (path: string, prefix: string) =>
  prefix === "all" || path === prefix || path.startsWith(`${prefix}.`);

const distance = (a: string, b: string) => {
  let row = Array.from({ length: b.length + 1 }, (_, index) => index);

  for (let i = 1; i <= a.length; i += 1) {
    const next = [i];

    for (let j = 1; j <= b.length; j += 1) {
      next.push(
        Math.min(
          (row[j] ?? 0) + 1,
          (next[j - 1] ?? 0) + 1,
          (row[j - 1] ?? 0) + (a[i - 1] === b[j - 1] ? 0 : 1)
        )
      );
    }

    row = next;
  }

  return row[b.length] ?? 0;
};

export const nearest = (
  path: string,
  options: readonly string[],
  limit = 2
): readonly string[] =>
  options
    .map((option) => ({ option, cost: distance(path, option) }))
    .toSorted((a, b) => a.cost - b.cost || a.option.localeCompare(b.option))
    .slice(0, limit)
    .map(({ option }) => option);
