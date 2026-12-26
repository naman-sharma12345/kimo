# Director eval

A fixed, repeatable test of how well a model edits a short through kimo-mcp. Three footage sets, one brief each, reported as separate measurements against the supplied brief. No second model is contacted to grade a run, and the harness does not change the director's edit to suit a house style.

    python3 gen_footage.py OUT            # deterministic footage: OUT/talk, OUT/cafe, OUT/vlog, each with truth.json
    FOOTAGE=OUT SCORE_KIMO=/path/kimo-mcp python3 run_eval.py plan.json results/

Model credentials come from the environment: the Anthropic base URL and API key for Anthropic editing models,
the OpenAI-compatible base URL and API key for other hosts (see the variable names at the top of agent.py).

A plan is a JSON list of runs: `{"name", "model", "adapter": "anthropic"|"openai", "set": "talk"|"cafe"|"vlog", "kimo": "/path/kimo-mcp",
"tools": "grouped"|"director"|..., "docs": ["docs/DIRECTOR_QUICKSTART.md"]}`. `agent.py` is the director loop (one model, kimo over stdio,
tool results capped at 12,000 chars, the two newest images kept); `score.py --out DIR --footage SET --kimo KIMO` measures one finished run.

The sets (`truth.json` holds what the scorer checks against):

- talk: a talking head in two takes (the first flubbed), a shaky street shot, a desk shot, a dark blue street pan. 15-20 s short with b-roll over speech, captions, title.
- cafe: no speech. Six product shots (one shaky, one dark, one over-exposed) and a 120 BPM track. 15 s music reel cut on the beat with text.
- vlog: two speakers (one with a false start, one quieter), a shaky walk, a food shot, a dark outro. 20-30 s.

Measured checks (each 0..1 where applicable; no composite rating; an unusable export reports finished=false): finished (right size, has sound), duration,
exposure (no black or blown frames), loudness (-14 +-1 LUFS), peak (<= -1 dBFS), b-roll only during speech, best take used, dead air,
caption sync and words, cuts on pauses or beats, speaker balance, shots used, text present, stabilized (jitter vs the raw shot),
grade (luma and cast of the defect shots), text inside the platform safe area (kimo's own compute_text_bounds vs TikTok's UI zones).
Run output includes the individual checks and their notes. Historical scored output can be archived; start new runs in a fresh results directory.

## Director mode and validation (added for small models)

- `director_mode.md`: the step guide given to the model with `--tools director --allow ...`. `{footage_list}`, `{footage}` and `{out}` are filled in by agent.py.
- `check_export.py`: duration, codec, black share and frozen share of an export.
- `make_pair.py`: labelled side-by-side of two exports.
- agent.py autosaves the project after each change and reloads it if the Kimo server restarts.
- `--fonts DIR` sets KIMO_FONTS.
