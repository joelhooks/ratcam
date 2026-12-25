// Run with Node 24 or Bun. No input model: the three profiles make the skin.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

type Point = [number, number, number]
type Face = [number, number, number]
type Hair = { face: Face, weights: Point, size: number }

function mix(points: Point[], weights: number[]): Point {
  const sum = (axis: number) => points.reduce((s, p, i) => s + p[axis] * weights[i], 0)
  return [sum(0), sum(1), sum(2)]
}

function between(a: Point, b: Point, t: number) {
  return mix([a, b], [1 - t, t])
}

// Height, half width, half depth. Each profile tapers to a point at both ends.
const trunk: Point[] = [[-4,0,0], [-3,2,2], [-1,3,2], [1,1,1], [2,0,0]]
const head: Point[] = [[0,0,0], [1,1,1], [2,2,2], [3,1,1], [4,0,0]]
const ear: Point[] = [[3,0,0], [4,1,.5], [6,1,.5], [7,0,0]]

function profile(rows: Point[], x: number, y: number, z: number) {
  for (let i = 1; i < rows.length; i++) {
    const [a, w, d] = rows[i - 1], [b, u, v] = rows[i]
    if (z < a || z > b) continue
    const t = (z - a) / (b - a)
    const radius = w + t * (u - w), depth = d + t * (v - d)
    const aspect = depth ? radius / depth : 1
    return Math.sqrt(x*x + (aspect*y)**2) - radius
  }
  return Math.sqrt(x*x + y*y) + Math.min(Math.abs(z - rows[0][0]), Math.abs(z - rows[rows.length - 1][0]))
}

function blend(a: number, b: number, width: number) {
  const overlap = Math.max(0, width - Math.abs(a - b))
  return Math.min(a, b) - overlap**2 / (4 * width)
}

function field(x: number, y: number, z: number) {
  const body = blend(profile(trunk, x, y, z), profile(head, x, y, z), 1)
  // Lean the ear, then fold its edges forward.
  const local = x - .5 * Math.max(0, z - 4)
  return blend(body, profile(ear, local, y + .5 * local**2, z), .5)
}

function skin() {
  const cells = new Map<string, number>()
  const hits: Point[][] = []
  const triangles: Face[] = []
  // Sample between grid marks so the tips don't land on grid corners.
  const grid = (i: number) => (i + .5) / 4
  const sample = ([x, y, z]: Point) => field(grid(x), grid(y), grid(z))
  for (let x = -16; x <= 16; x++) {
    for (let y = -12; y <= 12; y++) {
      for (let z = -20; z <= 32; z++) {
        const p: Point = [x, y, z]
        const left = sample(p)
        for (let axis = 0; axis < 3; axis++) {
          const q: Point = [...p]
          q[axis]++
          const right = sample(q)
          if ((left < 0) === (right < 0)) continue
          const [u, v, w] = between(p, q, left / (left - right))
          const hit: Point = [grid(u), grid(v), grid(w)]
          // Four cells share this crossing. Walk around it to make a quad.
          const loop = []
          for (const [i, j] of [[0,0], [-1,0], [-1,-1], [0,-1]]) {
            const cell = [...p]
            cell[(axis + 1) % 3] += i
            cell[(axis + 2) % 3] += j
            const key = cell.join(',')
            let index = cells.get(key)
            if (index === undefined) {
              index = hits.length
              cells.set(key, index)
              hits.push([])
            }
            hits[index].push(hit)
            loop.push(index)
          }
          const [a, b, c, d] = left < 0 ? loop : loop.reverse()
          triangles.push([a, b, c], [a, c, d])
        }
      }
    }
  }
  const points = hits.map(group => mix(group, group.map(() => 1 / group.length)))
  const edges = new Map<string, number>()
  for (const [a, b, c] of triangles) {
    for (const [i, j] of [[a,b], [b,c], [c,a]]) {
      const key = i < j ? `${i},${j}` : `${j},${i}`
      edges.set(key, (edges.get(key) ?? 0) + 1)
    }
  }
  if ([...edges.values()].some(n => n !== 2)) throw Error('Open edge or saddle: check the profiles.')
  return { points, triangles }
}

function bend(p: Point, pivot: number, angle: number) {
  if (angle === 0) return p
  const [x, y, z] = p, c = Math.cos(angle), s = Math.sin(angle)
  const turned: Point = [x*c - (z-pivot)*s, y, pivot + x*s + (z-pivot)*c]
  const t = Math.min(1, Math.max(0, z - pivot + .5))
  return between(p, turned, t*t*(3 - 2*t))
}

function frame(points: Point[], face: Face) {
  const corners = face.map(i => points[i])
  const [a, b, c] = corners
  const [x, y, z] = b.map((value, i) => value - a[i])
  const [u, v, w] = c.map((value, i) => value - a[i])
  const normal: Point = [y*w - z*v, z*u - x*w, x*v - y*u]
  const area2 = Math.sqrt(normal.reduce((sum, n) => sum + n*n, 0))
  if (area2 < 1e-10) throw Error('A triangle collapsed.')
  return { corners, normal, area2 }
}

function groom(points: Point[], triangles: Face[]): Hair[] {
  // Same seed, same hairs. Larger triangles get proportionally more roots.
  let seed = 7
  function random() {
    seed = seed * 16807 % 2147483647
    return seed / 2147483647
  }
  let total = 0
  const areas = triangles.map(face => total += frame(points, face).area2)
  return Array.from({ length: 400 }, () => {
    const pick = random() * total
    const face = triangles[areas.findIndex(area => area > pick)]
    const [u, v] = [random(), random()].sort((a, b) => a - b)
    return { face, weights: [u, v - u, 1 - v], size: .1 + .3 * random() }
  })
}

const folder = process.argv[2]
if (!folder) {
  console.error('Give me a new directory: node examples/seedling/seedling.ts NEW_DIRECTORY')
  process.exit(1)
}
try {
  mkdirSync(folder)
} catch (error) {
  console.error(error instanceof Error && 'code' in error && error.code === 'EEXIST'
    ? `${folder} already exists. Choose a new directory.` : `Could not create ${folder}. Check its parent directory.`)
  process.exit(1)
}

const { points: upright, triangles } = skin()
const hairs = groom(upright, triangles)
for (const [name, angle] of Object.entries({ upright: 0, bow: .5 })) {
  // Bend the ear first. Then the head carries the bent ear along with it.
  const posed = upright.map(p => bend(bend(p, 3.5, 2 * angle), 1, angle))
  const lines = posed.map(p => `v ${p.join(' ')}`)
  for (const [a, b, c] of triangles) lines.push(`f ${a+1} ${b+1} ${c+1}`)

  const hairSkin = posed // Exercise: change posed to upright.
  let start = posed.length + 1
  for (const { face, weights, size } of hairs) {
    const { corners, normal, area2 } = frame(hairSkin, face)
    const root = mix(corners, weights)
    const tip = mix([root, normal], [1, size / area2])
    lines.push(`v ${root.join(' ')}`, `v ${tip.join(' ')}`, `l ${start} ${start+1}`)
    start += 2
  }
  writeFileSync(join(folder, `${name}.obj`), lines.join('\n') + '\n', { flag: 'wx' })
}
console.log(`${upright.length} skin points, ${triangles.length} triangles, ${hairs.length} hairs`)
