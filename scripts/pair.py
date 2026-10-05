"""Side-by-side ours | ref | diff for names in target/plref: python scripts/pair.py out.png name..."""
import sys
from PIL import Image
out, names = sys.argv[1], sys.argv[2:]
ims = []
for n in names:
    row = [Image.open(f'target/plref/{n}-{k}.png').convert('RGB') for k in ('ours', 'ref', 'diff')]
    w, h = row[1].size
    row = [r.resize((w, h)) for r in row]
    strip = Image.new('RGB', (w * 3 + 8, h), (255, 0, 255))
    for i, r in enumerate(row):
        strip.paste(r, (i * (w + 4), 0))
    ims.append(strip.resize((768 + 8, int(h * 768 / (w * 3)))))
H = sum(i.size[1] + 4 for i in ims)
sheet = Image.new('RGB', (776, H), (40, 40, 40))
y = 0
for i in ims:
    sheet.paste(i, (0, y)); y += i.size[1] + 4
sheet.save(out)
