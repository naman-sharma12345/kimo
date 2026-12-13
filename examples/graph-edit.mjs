// node examples/graph-edit.mjs target/dials [first.mp4 second.mp4]
// Pass --json to print an editable batch without building or invoking the CLI.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { edgeCrossfade, dial, inkCut, whipCut } from './motion-kit.mjs'

const args = process.argv.slice(2)
const flags = new Set(args.filter(x => x.startsWith('--')))
const [directory = 'target/dials', ...files] = args.filter(x => !x.startsWith('--'))
if (![0, 2].includes(files.length)) throw Error('Supply either zero or two video paths')
const dir = resolve(directory)
const project = resolve(dir, 'edit.kimo')
const video = resolve(dir, 'edit.mp4')
const width = 1280, height = 720, fps = 30
const frames = 72, overlap = 18
const duration = frames / fps, start = (frames - overlap) / fps, seconds = overlap / fps
const ops = [{ tool: 'project_set', args: { name: 'Graph edit', width, height, fps, render_quality: 'current' } }]
const ref = (i, field) => '$' + i + '.' + field
for (const [i, id] of ['outgoing', 'incoming'].entries()) {
  const layer = 'track' + i
  ops.push({ id: layer, tool: 'add_track', args: { name: id } })
  if (files.length) ops.push({ id: 'media' + i, tool: 'import_media', args: { path: resolve(files[i]) } })
  const source = files.length
    ? { source_type: 'media', asset_id: ref('media' + i, 'asset_id'), fit: 'cover' }
    : { source_type: 'solid', color: [0, 0, 0, 1] }
  ops.push({ id, tool: 'add_clip', args: { track_id: ref(layer, 'track_id'), start: i * start, duration, ...source } })
  if (!files.length) ops.push({ tool: 'add_vfx_graph', args: {
    clip_id: ref(id, 'clip_id'), fade: 0, graph: dial({ dark: i === 0, height })
  } })
}
const from = ref('outgoing', 'clip_id'), to = ref('incoming', 'clip_id')
ops.push({ tool: 'add_transition', args: {
  clip_id: to, kind: 'vfx_graph', duration: seconds, ease: 'in_out_cubic', auto_ab: false,
  graph: flags.has('--whip') ? whipCut({ width, fps }) : inkCut({ height })
} })
if (files.length) ops.push(...edgeCrossfade(from, to, seconds))
const batch = JSON.stringify({ ops }, null, 2)
if (flags.has('--json')) {
  console.log(batch)
} else {
  const bin = process.env.KIMO_BIN || resolve('target/gate/kimo' + (process.platform === 'win32' ? '.exe' : ''))
  if (existsSync(project) || existsSync(video)) throw Error('Choose an unused output directory')
  mkdirSync(dir, { recursive: true })
  writeFileSync(resolve(dir, 'edit.json'), batch, { flag: 'wx' })
  execFileSync(bin, ['call', 'batch', '--project', project, '--args', '-'], {
    input: batch, stdio: ['pipe', 'inherit', 'inherit']
  })
  execFileSync(bin, ['export', project, video, '--crf', '15'], { stdio: 'inherit' })
  console.log(video)
}
