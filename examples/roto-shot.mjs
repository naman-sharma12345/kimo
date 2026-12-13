// node examples/roto-shot.mjs footage.mov anchors.json target/shot
// Anchors use zero-based source frames. Supply normalized [x,y] or PathPt objects.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const [file, description, output] = process.argv.slice(2)
if (!output) throw Error('Expected footage, anchor JSON and an unused output directory')
const dir = resolve(output)
if (existsSync(dir)) throw Error('Choose an unused output directory')
const spec = JSON.parse(readFileSync(description, 'utf8'))
const anchors = spec.anchors
if (!Array.isArray(anchors) || !anchors.length) throw Error('Provide at least one anchor')
const bin = process.env.KIMO_BIN || resolve('target/gate/kimo' + (process.platform === 'win32' ? '.exe' : ''))
const project = resolve(dir, 'shot.kimo')
mkdirSync(dir, { recursive: true })
function call(tool, args) {
  return JSON.parse(execFileSync(bin, ['call', tool, '--project', project, '--args', '-'], {
    input: JSON.stringify(args), encoding: 'utf8', stdio: ['pipe', 'pipe', 'inherit'], maxBuffer: 32 * 1024 * 1024
  }))
}
const media = call('import_media', { path: resolve(file) })
const fps = spec.fps ?? media.fps
const duration = spec.duration ?? media.duration
if (!(fps > 0 && duration > 0)) throw Error('Supply fps and duration for media without timing metadata')
call('project_set', { width: media.width, height: media.height, fps, render_quality: 'current' })
const { track_id } = call('add_track', { name: 'Subject' })
const { clip_id } = call('add_clip', { track_id, source_type: 'media', asset_id: media.asset_id, start: 0, duration })
const shape = key => key.points.map(p => Array.isArray(p) ? { x: p[0], y: p[1] } : p)
const { mask_id } = call('add_mask', { clip_id, kind: 'path', points: shape(anchors[0]), interp: 'linear' })
const target = { clip_id, mask_id }
for (const key of anchors) {
  if (!Number.isInteger(key.frame) || key.frame < 0 || key.frame / fps >= duration)
    throw Error('Each anchor needs a frame within the clip')
  call('set_mask_path_key', { ...target, time: key.frame / fps, points: shape(key), hold: !!key.hold })
}
const report = call('roto_solve', { detail: 3, ...spec.solve, ...target })
const review = call('roto_review', { ...target, threshold: spec.threshold ?? 0.45, details: true })
writeFileSync(resolve(dir, 'review.json'), JSON.stringify({ ...target, fps, ...review }, null, 2))
const times = review.review_ranges.slice(0, 5).map(range => range.suggested_key)
if (!times.length) times.push(anchors[0].frame / fps)
for (const time of times) {
  const frame = Math.round(time * fps)
  for (const view of ['overlay', 'cutout']) {
    call('render_mask', { ...target, time, view, path: resolve(dir, frame + '-' + view + '.png') })
  }
}
console.log(JSON.stringify({ project, ...target, ...report }, null, 2))
