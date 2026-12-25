import { defineContract, implement, type InputSchema, type PlainSchema } from '@rat-stack/capability/define'
import { Effect } from 'effect'
import { Ratcam } from './client.js'
import { RatcamFailure } from './errors.js'

// Two picture writers are classified as reads, and two file listings
// never write. Keep those exceptions specific to the reviewed effect.
const pictures = new Set(['snapshot.render', 'window.capture'])
const listings = new Set(['character.list', 'fits.list'])

export function command<const N extends string, I extends InputSchema, O extends PlainSchema>(
  name: N, description: string, input: I, output: O,
  effect: 'read' | 'files' | 'live' | 'edit', undoable: boolean,
) {
  const contract = defineContract(name, {
    input, output, description, failure: RatcamFailure,
    annotations: { readOnly: effect === 'read' ? !pictures.has(name) : effect === 'files' && listings.has(name) },
  })
  return { ...implement(contract, params => Effect.flatMap(Ratcam, client => client.call(contract, params))), effect, undoable }
}
