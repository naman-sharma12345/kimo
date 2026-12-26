# Remove a coloured fringe without shrinking your matte

A foreground plate may have a good alpha silhouette but green or bright
background RGB left in hair, antialiasing or defocused edges. `edge_extend`
replaces that **straight colour**, not the matte, using the nearest trusted
interior colour on the same frame. Unlike a blur, it chooses a single donor
instead of averaging across differently coloured parts of the subject.

Apply the graph to a **cutout**: run it downstream of the keyer, or feed it the
result of a graph `mask_apply`. An opaque original with no cutout is a no-op.

```json
{
  "nodes": [
    {"id":"clean","type":"edge_extend","inputs":{"source":"__frame__"},
     "params":{"radius":6,"core_alpha":0.95,"strength":0.8,"target":"fringe"}}
  ],
  "output":"clean"
}
```

Attach with `add_vfx_graph` and the clip ID. Use the resulting layer over the
new background with normal source-over. The original fractional alpha, including
at hair edges, is unchanged bit for bit. `strength:1` copies the donor RGB
exactly (including signed and >1 working values); intermediate strength
interpolates in linear light. Controls are static. Animate the graph effect's
overall mix if needed.

- **radius**: maximum Euclidean distance, in current rendered pixel centres,
  from a trustworthy RGB donor (0..4096; default 8). For a half-resolution
  preview halve the radius to match the full-size design.
- **core_alpha**: a pixel must have at least this opacity and finite RGB before
  its colour can be extended (0.000001..1; default 0.95). On ties, the lower x,
  then lower y, wins. Radius zero or no eligible donor is a no-op.
- **target**: `fringe` changes only 0 < alpha < core_alpha. Set
  `fringe_and_padding` to write hidden RGB in fully transparent pixels as
  well. A later premultiply/export can discard that invisible padding.
- Pixels lacking a local core stay as authored. The operator cannot reconstruct
  new colours in isolated hairs or translucent glass. Use on individual mattes
  before merging nearby subjects; a closer adjacent core otherwise wins.

The exact distance transform is linear in pixel count, not radius squared.
Scratch beyond its input and output is one four-byte index per pixel plus one
row of envelope entries (at most 16 bytes per column on 64-bit). No background
plate, neural inference, full-frame channel pyramid or GPU backend is needed.
