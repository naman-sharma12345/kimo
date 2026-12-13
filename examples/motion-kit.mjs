// Dependency-free graph builders for Kimo's batch API. All return plain JSON.
// The caller chooses whether to send it to the CLI, MCP or a project generator.

export function curve(...points) {
  if (!points.length) throw Error('A curve needs a point')
  const keys = points.map(([t, v, ease = 'linear'], i) => {
    if (![t, v].every(Number.isFinite) || (i && t <= points[i - 1][0]))
      throw Error('Expected finite values at increasing times')
    return Array.isArray(ease) ? { t, v, bez: ease } : { t, v, ease }
  })
  return { base: keys[0].v, keys }
}

export const layer = (id, type, inputs = {}, params = {}) => ({ id, type, inputs, params })
export const graph = (...nodes) => ({ nodes, output: nodes.at(-1).id })
const through = (id, type, source, params) => layer(id, type, { source }, params)
const peak = value => curve([0, 0, 'in_out'], [0.5, value, 'in_out'], [1, 0])

// Both inputs hold live footage. The reveal and the refraction share the same
// map, so their features stay registered even when the cut duration changes.
export function inkCut({ height = 720, seed = 41, strength = 1 } = {}) {
  const refract = (id, source, direction) => layer(id, 'displace', { source, map: 'paper' }, {
    kind: 'height', edge: 'mirror', dispersion: 0.12,
    x: peak(direction * height * strength), y: peak(direction * height * strength * 0.65)
  })
  return graph(
    layer('paper', 'field', {}, {
      seed, scale: 3.6, roughness: 0.57, octaves: 6, contrast: 1.5,
      warp: 0.42, phase: curve([0, 0], [1, 0.18])
    }),
    refract('outgoing', '__from__', 1),
    refract('incoming', '__to__', -1),
    layer('reveal', 'mix', { a: 'outgoing', b: 'incoming', map: 'paper' }, { softness: 0.24 }),
    through('light', 'bloom', 'reveal', {
      threshold: 0.48, intensity: peak(0.6), levels: 6, tint: [1, 0.84, 0.58]
    })
  )
}

export function whipCut({ width = 1280, fps = 24, direction = 1 } = {}) {
  const dx = direction * width
  return graph(
    through('exit', 'affine', '__from__', { edge: 'mirror', x: curve([0, 0], [1, -dx]) }),
    through('enter', 'affine', '__to__', { edge: 'mirror', x: curve([0, dx], [1, 0]) }),
    layer('cross', 'mix', { a: 'exit', b: 'enter' }, {
      progress: curve([0.36, 0, 'in_out'], [0.64, 1])
    }),
    through('shutter', 'exposure', 'cross', { duration: 0.5 / fps, samples: 12, curve: 'triangle' })
  )
}

// A single index mark becomes a dial, then turns into a wave. The stagger
// controls each instance's placement clock without duplicating its pixels.
export function dial({ dark = true, height = 720 } = {}) {
  const ink = [0.033, 0.081, 0.121], bone = [1, 0.895, 0.69], orange = [1, 0.25, 0.05]
  const count = dark ? 60 : 36
  const period = 2.4
  const spin = dark ? 360 : -360
  return graph(
    layer('stock', 'solid', {}, { color: dark ? ink : bone }),
    layer('mark', 'shape', {}, {
      shape: 'rect', w: dark ? 0.004 : 0.009, h: 0.13, cy: 0.195, feather: 0.001,
      color: dark ? bone : ink
    }),
    through('ring', 'repeater', 'mark', {
      count, delay: period / count,
      scale_y: { base: 1, expr: [{ op: 'sin', freq: 2 / period, amp: 0.32, phase: 0 }] },
      rotation: curve([-period, -spin / 4], [2 * period, spin / 2]),
      step_rotation: (360 + spin / 4) / count
    }),
    layer('print', 'blend', { a: 'stock', b: 'ring' }),
    layer('dot', 'shape', {}, { radius: 0.027, cy: 0.34, feather: 0.001, color: orange }),
    through('ticks', 'repeater', 'dot', {
      count: 5, step_rotation: 72, rotation: curve([0, 0], [period, -spin]),
      step_scale: 0.84, decay: 0.93, x: height * 0.005
    }),
    layer('finish', 'blend', { a: 'print', b: 'ticks' })
  )
}

// Sample sine/cosine gains on a common grid. Kimo interpolates the gain
// on its audio clock independently of the video's easing or frame rate.
export function audioOverlap(from, to, start, duration) {
  if (!(duration > 0 && start >= 0)) throw Error('Invalid audio overlap')
  return Array.from({ length: 17 }, (_, i) => {
    const t = i / 16, angle = t * Math.PI / 2
    const key = (clip_id, time, value) => ({
      tool: 'set_audio_volume_key', args: { clip_id, time, value }
    })
    return [
      key(from, start + t * duration, i === 16 ? 0 : Math.cos(angle)),
      key(to, t * duration, Math.sin(angle))
    ]
  }).flat()
}

// For two aligned clip edges. Leaves volume automation untouched.
export function edgeCrossfade(from, to, seconds, fade_curve = 'equal_power') {
  if (!Number.isFinite(seconds) || seconds <= 0) throw Error('Expected a positive overlap')
  return [
    { tool: 'set_audio', args: { clip_id: from, fade_out: seconds, fade_curve } },
    { tool: 'set_audio', args: { clip_id: to, fade_in: seconds, fade_curve } }
  ]
}

// A secondary grade driven by a separate clean plate or the image itself.
// Use an independent key plate to keep the selection stable under grading.
export function secondary(clip_id, selection, correction, keyClip) {
  const input = keyClip ? 'plate' : '__frame__'
  const nodes = keyClip ? [layer(input, 'input')] : []
  return { tool: 'add_vfx_graph', args: {
    clip_id, fade: 0,
    ...(keyClip && { clip_inputs: { plate: keyClip }, hide_inputs: true }),
    graph: graph(
      ...nodes,
      layer('key', 'qualifier', { source: input }, { ...selection, output: 'mask' }),
      layer('correct', 'grade', { source: '__frame__', mask: 'key' }, correction)
    )
  } }
}

// Frame ranges use original timeline coordinates. The engine merges overlaps.
export function extractFrames(ranges, track_ids) {
  return { tool: 'extract_frames', args: { ranges, ...(track_ids && { track_ids }) } }
}

// Put live foreground and background footage behind one reusable graph.
// The host can be an empty solid on a third track. The key removes a soft
// band around green and the final correction affects the foreground only.
export function compositePlates(host, foreground, background, options = {}) {
  return { tool: 'add_vfx_graph', args: {
    clip_id: host, fade: 0, hide_inputs: true, clip_inputs: { foreground, background },
    graph: graph(
      layer('foreground', 'input'),
      layer('background', 'input'),
      through('subject', 'qualifier', 'foreground', {
        hue: 120, width: 22, feather: 10, sat_min: 0.28, sat_soft: 0.09,
        grow: 0.5, blur: 0.6, ...options.selection, invert: 1, output: 'cutout'
      }),
      through('match', 'grade', 'subject', options.correction || {}),
      layer('picture', 'blend', { a: 'background', b: 'match' })
    )
  } }
}
