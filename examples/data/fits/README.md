# Fits library

Every wearable is one RON file in `items/`. Outfits are named sets in `outfits/`. The editor
loads the built-ins compiled into the binary first, then every file here (same `id` wins), so
dropping a file in and relaunching is enough. The editor's **SAVE OUTFIT** writes to `outfits/`.

## Item

```ron
Item(
    id: "hat.beanie",              // unique, dotted: <kind>.<name>
    name: "Beanie",                // shown in the wardrobe
    socket: head_top,              // where it attaches (follows the rig)
    slots: ["head.top"],           // exclusive claims; the first one groups it in the wardrobe
    tags: ["hat", "beanie", "cozy"],
    conflicts: [],                 // extra conflicts: an id, "tag:x" or "slot:x"
    requires: [],                  // needs another worn item: an id or "tag:x"
    coexists: [],                  // may share a slot with these: an id or "tag:x"
    variants: [                    // colourways; base/accent/detail feed the Mat slots
        Variant(id: "orange", base: (0.92, 0.45, 0.12), accent: (0.95, 0.92, 0.85)),
    ],
    mesh: Recipe([ /* Parts */ ]), // or File(path: "meshes/x.glb", fallback: [ /* Parts */ ])
)
```

**Sockets:** `head_top`, `brow`, `eye_l`, `eye_r`, `ear_l`, `ear_r`, `nose`, `neck`, `back`,
`prop_r`. Frames are +Y up and +Z out of the face (for eyes, +Z points out of the eye). Units are
the head's: the cranium is about 1.0 wide.

For `socket: prop_r` and `slots: ["hand.r"]`, put the grip at local Y = 0.39: the built-in rat’s moving right paw holds the item 0.39 units above its origin. With `show_arms: false` the socket stays fixed.

**Rules:**

- Two items that claim the same slot swap each other out, unless either lists the other in
  `coexists`. The crown, top hat, beanie and wizard hat share `head.top`. The monocle shares
  `face.eyes` with sunglasses but `coexists: ["tag:glasses"]`, so it can go over them.
- `conflicts` adds rules that aren't about slots. For example, the headphones conflict with
  `tag:beanie`.
- `requires`: the boot-ROM ruby needs `crown.circuit`. Remove the crown and the ruby goes too.
- Locked items (the wardrobe's lock toggle) never get removed. An equip that would remove one
  fails and says why.

## Part

```ron
Part(
    shape: Cylinder(0.25, 0.28, 0.13, 9), // see shapes below
    pos: (0.0, 0.0, 0.0),                  // in the socket frame
    rot: (0.0, 0.0, 0.0),                  // degrees, applied Y then X then Z
    scale: (1.0, 1.0, 1.0),
    mat: Base,                             // Base | Accent | Detail | Rgb(r, g, b)
    mirror_x: false,                       // also emit a copy mirrored across X
    radial: 7,                             // optional: repeat N times around +Y
)
```

Shapes: `Box(x, y, z)` (centred), `Cylinder(r_bottom, r_top, height, segments)` (along +Y
from 0; `r_top: 0` makes a cone or pyramid), `Sphere(rx, ry, rz, segments, rings)`,
`Dome(rx, ry, rz, segments, rings)` (upper half), `Torus(major, minor, segments, sides,
arc_degrees)` (in the XZ plane), and `Line([(x, y, z), ...], width_px)`.

Keep it low poly: 4–12 segments.

## Adding an item

1. Copy the closest file in `items/`, change `id`, `name`, `socket`, `slots` and `tags`, and
   edit the parts.
2. Relaunch the editor (`run-td.sh`). Parse errors show in the wardrobe status line.
3. To bake it into the binary as a built-in, add it to `BUILTIN_ITEMS` in
   `crates/ratcam-avatar/src/fits.rs`.
4. `cargo test -p ratcam-avatar` checks that every built-in parses and that the rules hold.
