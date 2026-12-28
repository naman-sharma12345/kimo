#!/usr/bin/env python3
"""Run native reel acceptance once; keep the actual WAVs and measured QC panel.

    python3 tools/validation/native_sound_bed_reel_panel.py BIN NEW_OUTPUT_DIR

The entire acceptance gate must return before any success panel is drawn.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import sys

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests'))
from native_sound_bed_reel_stdio import Kimo, proof


def file_hash(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda: f.read(1024 * 1024), b''):
            h.update(block)
    return h.hexdigest()


def draw_panel(metrics, reel, path):
    rows = reel['outputs']
    surround = next(row for row in rows if row['layout'] == 'surround71')
    lfe = next(row for row in surround['speakers'] if row['speaker'] == 'LFE')
    levels = metrics['pcm24_individual_lfe_dbtp'] + [lfe['estimated_true_peak_dbtp']]
    # All four displayed values are native measurements, not the expectation.
    assert len(levels) == 4 and all(math.isfinite(n) for n in levels)
    assert max(levels[:-1]) < 0 < levels[-1]

    im = Image.new('RGB', (1340, 890), '#0e1620')
    d = ImageDraw.Draw(im)

    def text(x, y, value, size=21, color='#eff4fa', bold=False):
        names = ('DejaVuSans-Bold.ttf', 'arialbd.ttf') if bold else ('DejaVuSans.ttf', 'arial.ttf')
        for name in names:
            try:
                font = ImageFont.truetype(name, size)
                break
            except OSError:
                continue
        else:
            font = ImageFont.load_default()
        d.text((x, y), value, font=font, fill=color)

    text(40, 27, 'KIMO  /  NATIVE SOUND DELIVERY', 21, '#8fead8', True)
    text(40, 66, 'The peak that only exists at the edit', 38, bold=True)
    text(40, 122, 'Three cue prints, the same exact PCM words, and a 4× meter that keeps its history across the join.', 21)
    d.rounded_rectangle((38, 179, 1302, 552), radius=14, fill='#1b293a')
    text(64, 201, '7.1 LFE channel  ·  estimated true peak (dBTP)', 25, bold=True)
    floor = min(-6, math.floor(min(levels)) - 1)
    ceiling = max(2, math.ceil(max(levels)) + 1)
    def x(db):
        return 255 + round((db-floor) / (ceiling-floor) * 835)
    for i, (label, n) in enumerate(zip(('Cue 1', 'Cue 2', 'Cue 3', 'Continuous reel'), levels)):
        y = 276 + 60*i
        color = '#80c7f5' if i < 3 else '#ffc67e'
        text(66, y, label, 21, color, True)
        d.rectangle((x(floor), y+4, x(n), y+23), fill=color)
        text(1125, y, f'{n:+.3f}', 22, color, True)
    d.line((x(0), 262, x(0), 484), fill='#fff5dc', width=2)
    text(x(0)-61, 502, '0 dBTP ceiling', 16, '#fff5dc')
    text(40, 586, 'What was actually checked', 27, bold=True)
    facts = [
        f"{metrics['reel_frames']:,} frames per print at 48 kHz  ·  stereo, 5.1(side), 7.1",
        f"{metrics['verified_payload_bytes']:,} stored payload bytes compared with original-word math and FFmpeg decoding",
        f"{len(metrics['cases'])} format cases: PCM24 and FLOAT32, each in RIFF and genuine RF64",
        f"{metrics['refusals']} rejected cases  ·  Linux post-copy mutation: " +
            ('verified refusal' if metrics['late_input_rehash_race'] else 'not requested'),
    ]
    for i, fact in enumerate(facts):
        text(44, 638+i*39, fact, 20)
    text(40, 812, 'Original nonmusical technical fixture. Finite reconstruction, not a loudness or subjective sound-quality certification.', 16, '#b2c7d7')
    text(40, 843, 'Native binary SHA-256: ' + metrics['engine_sha256'], 16, '#b2c7d7')
    im.save(path, optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('new_output_dir', type=Path)
    args = parser.parse_args()
    exe = args.binary.resolve(strict=True)
    if not exe.is_file() or not os.access(exe, os.X_OK):
        parser.error('expected an executable native MCP binary')
    out = args.new_output_dir.resolve()
    out.mkdir()  # refuse to mix a previous success panel with an incomplete run
    assets = out / 'native-files'
    assets.mkdir()
    before = file_hash(exe)
    with Kimo(str(exe), timeout=180) as k:
        metrics = proof(k, assets)
    if before != file_hash(exe):
        raise RuntimeError('native binary changed during acceptance')
    metrics['engine_sha256'] = before
    for label, case in metrics['cases'].items():
        assert file_hash(assets / label / 'manifest.json') == case['manifest_sha256']
    reel = json.loads((assets / 'riff-pcm' / 'manifest.json').read_bytes())
    for row in reel['outputs']:
        assert file_hash(assets / 'riff-pcm' / row['file']) == row['file_sha256']
    (out / 'metrics.json').write_text(json.dumps(metrics, indent=2)+'\n', encoding='utf-8')
    draw_panel(metrics, reel, out / 'native-bed-reel-proof.png')
    print(out / 'native-bed-reel-proof.png')


if __name__ == '__main__':
    main()
