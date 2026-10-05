"""Run every PeterLemon GSUTest ROM and build a contact sheet: python scripts/gsu-sweep.py [frames]"""
import os, subprocess, sys
root = os.environ.get('SNES_TESTS_DIR', os.path.join('tools', 'tests'))
frames = sys.argv[1] if len(sys.argv) > 1 else '300'
exe = os.path.abspath('target/release/snes-test.exe')
out = 'target/gsu'
os.makedirs(out, exist_ok=True)
base = os.path.join(root, 'PeterLemon', 'CHIP', 'GSU', 'GSUTest')
for t in sorted(os.listdir(base)):
    rom = os.path.join(base, t, f'GSU{t}.sfc')
    if not os.path.exists(rom):
        continue
    r = subprocess.run([exe, rom, '--frames', frames, '--png', f'{out}/{t}.png'], capture_output=True, text=True, timeout=300)
    line = [l for l in r.stdout.splitlines() if 'hash' in l]
    print(t, line[0].split('hash ')[1] if line else r.stderr.strip()[:200])
