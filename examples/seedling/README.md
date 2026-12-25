# Do the hairs bow too?

Make a seedling with one folded ear and 400 hairs. From the repo root, run these two commands with Node 24, or replace `node` with `bun`. No packages or build step. Pick a folder that doesn't exist yet.

```sh
node examples/seedling/seedling.ts first-bow
node examples/seedling/count-left-behind.ts first-bow
```

Open `first-bow/upright.obj` and `first-bow/bow.obj` in a 3D viewer. The ear bends as the head dips. If you only see skin, turn on loose lines. Each pose has 2,676 skin points and 5,348 triangles. The counter should report **0 of 400 hairs left behind**.

## Break one line

Each root remembers a triangle and how much weight to give each corner. What if the skin bows but the hairs keep using the upright corners? Guess how many hairs will come loose and where. If you're the coding agent, ask for that guess and wait before editing.

In `seedling.ts`, change `const hairSkin = posed` to `const hairSkin = upright`. Run both commands again with a fresh folder name. Compare the two bows, then undo the edit and check that the count returns to zero.

**Check your guess:** I got **94 of 400**. The counter calls a root loose if it's more than 0.3 units from the nearest skin vertex. The biggest gap grew from 0.23 to 3.6. All 400 hairs stayed put, but many were on parts that barely moved.
