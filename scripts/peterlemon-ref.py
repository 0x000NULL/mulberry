"""Render every PeterLemon ROM that ships a reference screenshot (<name>.png beside the .sfc,
often really a BMP) and score the match:
    python scripts/peterlemon-ref.py [filter] [--frames N] [--gsu]
--gsu scores only the SuperFX (CHIP/GSU) ROMs, which are skipped otherwise. The test root is
$SNES_TESTS_DIR/PeterLemon (default tools/tests/PeterLemon).
Writes target/plref/<name>-{ours,ref,diff}.png and prints match % per ROM (worst first)."""
import os, subprocess, sys
from PIL import Image, ImageChops
root = os.path.join(os.environ.get('SNES_TESTS_DIR', 'tools/tests'), 'PeterLemon')
gsu = '--gsu' in sys.argv
flt = sys.argv[1] if len(sys.argv) > 1 and not sys.argv[1].startswith('--') else ''
frames = int(sys.argv[sys.argv.index('--frames') + 1]) if '--frames' in sys.argv else 180
os.makedirs('target/plref', exist_ok=True)
rows = []
for d, _, files in os.walk(root):
    for f in files:
        if not f.endswith('.sfc') or 'MSU' in d or ('GSU' in d) != gsu:
            continue
        stem = f[:-4]
        ref = os.path.join(d, stem + '.png')
        if not os.path.exists(ref) or flt not in d:
            continue
        rom = os.path.join(d, f)
        out = f'target/plref/{stem}-ours.png'
        subprocess.run([os.path.abspath('target/release/snes-test.exe'), rom, '--frames', str(frames), '--png', out],
                       capture_output=True, timeout=120)
        try:
            a = Image.open(out).convert('RGB')
            b = Image.open(ref).convert('RGB')
        except Exception as e:
            rows.append((0.0, stem, f'error {e}'))
            continue
        if a.size != b.size:
            # References are 256 wide; hi-res renders are 512: compare at the reference size.
            a = a.resize(b.size, Image.NEAREST)
        diff = ImageChops.difference(a, b)
        # A pixel matches when every channel is within 8 (BGR555 -> 8-bit expansion differs).
        px = diff.load()
        w, h = b.size
        ok = sum(1 for y in range(h) for x in range(w) if max(px[x, y]) <= 8)
        b.save(f'target/plref/{stem}-ref.png')
        diff.point(lambda v: 255 if v > 8 else 0).save(f'target/plref/{stem}-diff.png')
        rows.append((100.0 * ok / (w * h), stem, f'{a.size} vs {b.size}'))
rows.sort()
for pct, stem, note in rows:
    print(f'{pct:6.2f}%  {stem}  {note}')
print(len(rows), 'ROMs;', sum(1 for r in rows if r[0] >= 99.9), 'at >= 99.9%')
