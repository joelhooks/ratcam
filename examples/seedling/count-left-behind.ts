// Read the seedling's bow.obj. OBJ indices start at 1; arrays start at 0.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const folder = process.argv[2]
if (!folder) {
  console.error('Give me the directory containing bow.obj.')
  process.exit(1)
}

const points: number[][] = []
const skin = new Set<number>()
const roots: number[] = []
for (const line of readFileSync(join(folder, 'bow.obj'), 'utf8').trim().split(/\r?\n/)) {
  const [kind, ...fields] = line.split(/\s+/)
  const values = fields.map(Number)
  if (kind === 'v') points.push(values)
  if (kind === 'f') for (const index of values) skin.add(index - 1)
  if (kind === 'l') roots.push(values[0] - 1)
}

// Measure to the nearest skin vertex, not the nearest point on a triangle.
const gaps = roots.map(root => {
  const [x, y, z] = points[root]
  let nearest = Infinity
  for (const index of skin) {
    const [u, v, w] = points[index]
    nearest = Math.min(nearest, Math.hypot(x-u, y-v, z-w))
  }
  return nearest
})
const loose = gaps.filter(gap => gap > .3).length
const furthest = Math.round(Math.max(...gaps) * 100) / 100
console.log(`${loose} of ${roots.length} hairs left behind. Furthest: ${furthest}`)
