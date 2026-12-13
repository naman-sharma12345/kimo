// Convert solved path motion to editable Kimo transform keys. No dependencies.
// The reference position is in source canvas pixels. Fit the whole outline,
// or pass a stable subset of vertex indices to follow a locally rigid feature.
function similarity(a, b) {
  const weights = a.map(() => 1)
  let apply, re, im
  for (let pass = 0; pass < 4; pass++) {
    const total = weights.reduce((sum, value) => sum + value, 0)
    const center = points => [0, 1].map(j =>
      points.reduce((sum, p, i) => sum + p[j] * weights[i], 0) / total)
    const [ax, ay] = center(a), [bx, by] = center(b)
    let dot = 0, cross = 0, norm = 0
    for (let i = 0; i < a.length; i++) {
      const x = a[i][0] - ax, y = a[i][1] - ay
      const u = b[i][0] - bx, v = b[i][1] - by
      norm += weights[i] * (x * x + y * y)
      dot += weights[i] * (x * u + y * v)
      cross += weights[i] * (x * v - y * u)
    }
    if (norm < 1e-8) throw Error('Choose at least two distinct track points')
    re = dot / norm
    im = cross / norm
    apply = ([x, y]) => [bx + re * (x - ax) - im * (y - ay), by + im * (x - ax) + re * (y - ay)]
    const errors = a.map((p, i) => {
      const [x, y] = apply(p)
      return Math.hypot(x - b[i][0], y - b[i][1])
    })
    const median = [...errors].sort((x, y) => x - y)[Math.floor(errors.length / 2)]
    const limit = Math.max(0.25, 1.5 * median)
    errors.forEach((e, i) => { weights[i] = limit / Math.max(limit, e) })
  }
  return { apply, angle: Math.atan2(im, re) * 180 / Math.PI, scale: Math.hypot(re, im) }
}

export function attachMotion(project, { clip_id, mask_id, target, reference, indices, pin, inverse = false }) {
  const clips = project.tracks.flatMap(track => track.clips)
  const source = clips.find(c => c.id === clip_id)
  const graphic = clips.find(c => c.id === target)
  const layer = source?.mask?.layers.find(l => l.id === mask_id)
  const keys = layer?.path_keys
  if (!keys?.length || !graphic) throw Error('Expected a tracked path and a target clip')
  const { width: w, height: h } = project
  const ref = reference === undefined ? keys[0] : keys.find(k => Math.abs(k.t - reference) < 1e-7)
  if (!ref) throw Error('Reference must be a stored path key time')
  const vertices = indices ?? ref.points.map((_, i) => i)
  const px = k => vertices.map(i => {
    const p = k.points[i]
    if (!p) throw Error('Invalid vertex index ' + i)
    return [p.x * w, p.y * h]
  })
  const base = px(ref)
  const origin = pin ?? [w / 2 + (graphic.props.x?.base ?? 0), h / 2 + (graphic.props.y?.base ?? 0)]
  const channels = { x: [], y: [], scale: [], rotation: [] }
  let angle = 0
  for (const key of keys) {
    const t = source.start + key.t - graphic.start
    const model = inverse ? similarity(px(key), base) : similarity(base, px(key))
    if (!(model.scale > 1e-6)) throw Error('Degenerate solve at ' + key.t)
    const [x, y] = model.apply(origin)
    angle = model.angle + 360 * Math.round((angle - model.angle) / 360)
    if (t < -1e-8 || t > graphic.duration + 1e-8) continue
    const values = {
      x: x - w / 2, y: y - h / 2, scale: (graphic.props.scale?.base ?? 1) * model.scale,
      rotation: (graphic.props.rotation?.base ?? 0) + angle
    }
    for (const [name, v] of Object.entries(values)) {
      channels[name].push({ t: Math.max(0, t), v, ease: 'linear', hold: key.hold ?? false })
    }
  }
  if (!channels.x.length) throw Error('No solved keys overlap the graphic')
  return Object.entries(channels).map(([property, keys]) => ({
    tool: 'set_keyframes', args: { clip_id: target, property, mode: 'replace_range', keys }
  }))
}
