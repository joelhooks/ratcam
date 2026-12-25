import { readFileSync, writeFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
import { Codegen, JsonSchema, Schema, SchemaRepresentation as Rep } from 'effect'

const { commands } = JSON.parse(readFileSync(new URL('../../docs/catalogue.json', import.meta.url), 'utf8'))
const out = new URL('./src/generated.ts', import.meta.url)
const roots = Object.create(null)
const references = Object.create(null)
const definitions = new Map()
const entries = []

// JSON Schema names are document-local. Rename the definitions AND local pointers
// before importing, so nested references (including Journal) keep their meaning.
function scoped(name, schema) {
  if (!schema.$defs?.Cue) return schema
  const target = name === 'performance.play' ? 'PerformanceCue' : 'BoothCue'
  if (Object.hasOwn(schema.$defs, target)) throw Error(`Duplicate ${target} in ${name}`)
  const { Cue, ...other } = schema.$defs
  return JSON.parse(JSON.stringify({ ...schema, $defs: { ...other, [target]: Cue } },
    (key, value) => key === '$ref' && value === '#/$defs/Cue' ? `#/$defs/${target}` : value))
}

for (const { name, description, effect, undoable, params_schema, result_schema } of commands) {
  const stem = name.split(/[._]/).map(p => p[0].toUpperCase() + p.slice(1)).join('')
  for (const [suffix, raw] of [['Input', params_schema], ['Output', result_schema]]) {
    const source = scoped(name, raw)
    for (const [key, value] of Object.entries(source.$defs ?? {})) {
      if (definitions.has(key) && !isDeepStrictEqual(definitions.get(key), value)) {
        throw Error(`${name}: conflicting $defs/${key}; scope it before importing`)
      }
      definitions.set(key, value)
    }
    const imported = Rep.fromJsonSchemaDocument(JsonSchema.fromSchemaDraft2020_12(source))
    const empty = suffix === 'Input' && source.title === 'NoParams' && !source.properties
    const doc = Rep.toRepresentation((empty ? Schema.Struct({}) : imported).ast)
    const root = stem + suffix
    if (root in roots || root in references) throw Error(`Duplicate binding ${root}`)
    roots[root] = doc.representation
    for (const [key, value] of Object.entries(doc.references)) {
      // Imported checks contain fresh closures. Compare their serializable metadata;
      // the complete raw definitions were checked above.
      if (key in roots || (key in references && JSON.stringify(references[key]) !== JSON.stringify(value))) {
        throw Error(`${name}: conflicting reference ${key}`)
      }
      references[key] = value
    }
  }
  const key = JSON.stringify(name)
  entries.push(`  ${key}: command(${key}, ${JSON.stringify(description)}, ${stem}Input, ${stem}Output, ${JSON.stringify(effect)}, ${undoable}),`)
}
const mod = new Codegen.Module()
mod.addSchemas(roots, { references })
const source = `// Generated from docs/catalogue.json by pnpm generate. Do not edit.
import { command } from './command.js'
${mod.print()}
export const commands = {
${entries.join('\n')}
} as const
`
if (process.argv.includes('--check')) {
  if (readFileSync(out, 'utf8') !== source) throw Error('Catalogue drift: run pnpm generate')
} else writeFileSync(out, source)
