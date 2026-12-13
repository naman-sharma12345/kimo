// A seamless procedural loop. Run after building kimo-cli with --profile gate.
// Pass a different output directory for each run. No npm packages required.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const bin = process.env.KIMO_BIN || resolve('target/gate/kimo' + (process.platform === 'win32' ? '.exe' : ''))
const dir = resolve(process.argv[2] || 'target/iris')
const project = resolve(dir, 'iris.kimo')
const video = resolve(dir, 'iris.mp4')
if (existsSync(project) || existsSync(video)) throw Error('Choose an unused output directory')
mkdirSync(dir, { recursive: true })

const duration = 3, fps = 24
const key = (base, end) => ({
  base, keys: [{ t: -duration, v: 2 * base - end }, { t: 2 * duration, v: 2 * end - base }]
})
const pulse = (base, peak) => ({
  base, keys: [base, peak, base].map((v, i) => ({ t: i * duration / 2, v, ease: 'in_out' }))
})
const rgb = hex => hex.match(/../g).map(v => parseInt(v, 16) / 255)
const ink = rgb('151822'), paper = rgb('f9ead0'), rust = rgb('a82716')
const gold = rgb('ffb943'), vermilion = rgb('fc5326')
const blades = Array.from({ length: 12 }, (_, i) => [
  [i / 12, rust], [(i + 0.42) / 12, vermilion], [(i + 0.86) / 12, gold],
  [(i + 0.97) / 12, paper], [(i + 1) / 12, rust]
]).flat()
const node = (id, type, params, inputs = {}) => ({ id, type, params, inputs })
const graph = {
  nodes: [
    node('blades', 'gradient', { kind: 'conic', angle_deg: key(0, 120), stops: blades, space: 'oklab' }),
    node('curl', 'effect', { effect_kind: 'twirl', angle: pulse(230, 550), radius: 0.64 }, { source: 'blades' }),
    node('aperture', 'gradient', {
      kind: 'radial', radius: 0.425, stops: [
        [0, ink], [pulse(0.19, 0.42), rust], [0.77, paper], [1, gold]
      ]
    }),
    node('lit', 'blend', { mode: 'multiply' }, { a: 'curl', b: 'aperture' }),
    node('rim', 'shape', { radius: 0.425, feather: 0 }),
    node('disc', 'mask_apply', { channel: 'alpha' }, { source: 'lit', mask: 'rim' }),
    node('field', 'blend', {}, { a: '__frame__', b: 'disc' }),
    node('pupil', 'shape', { radius: pulse(0.075, 0.17), feather: 0, color: ink }),
    node('iris', 'blend', {}, { a: 'field', b: 'pupil' }),
    node('moon', 'shape', { radius: 0.028, cy: 0.14, feather: 0, color: paper }),
    node('orbit', 'transform', { rotation: key(0, -360) }, { source: 'moon' }),
    node('all', 'blend', {}, { a: 'iris', b: 'orbit' }),
    node('shutter', 'exposure', { samples: 6, duration: 0.5 / fps }, { source: 'all' })
  ],
  output: 'shutter'
}

const ops = [
  { tool: 'project_set', args: { name: 'Iris', width: 1280, height: 720, fps, render_quality: 'current' } },
  { id: 'layer', tool: 'add_track', args: {} },
  { id: 'base', tool: 'add_clip', args: {
    track_id: '$layer.track_id', source_type: 'solid', start: 0, duration, color: ink
  } },
  { tool: 'add_vfx_graph', args: { clip_id: '$base.clip_id', graph, fade: 0 } }
]
writeFileSync(resolve(dir, 'graph.json'), JSON.stringify(graph, null, 2), { flag: 'wx' })
execFileSync(bin, ['call', 'batch', '--project', project, '--args', '-'], {
  input: JSON.stringify({ ops }), stdio: ['pipe', 'inherit', 'inherit']
})
execFileSync(bin, ['export', project, video, '--crf', '15'], { stdio: 'inherit' })
console.log(video)
