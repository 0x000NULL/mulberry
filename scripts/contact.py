"""Contact sheet of PNGs: python scripts/contact.py <dir> <out.png> [cols] [filter]"""
import sys, os
from PIL import Image, ImageDraw
d, out = sys.argv[1], sys.argv[2]
cols = int(sys.argv[3]) if len(sys.argv) > 3 else 8
flt = sys.argv[4] if len(sys.argv) > 4 else ''
files = sorted(f for f in os.listdir(d) if f.endswith('.png') and flt in f)
W, H = 256, 240
rows = (len(files) + cols - 1) // cols
sheet = Image.new('RGB', (cols * W, rows * H), (40, 40, 40))
dr = ImageDraw.Draw(sheet)
for i, f in enumerate(files):
    im = Image.open(os.path.join(d, f)).convert('RGB').resize((256, 224))
    x, y = (i % cols) * W, (i // cols) * H
    sheet.paste(im, (x, y))
    dr.text((x + 2, y + 226), f[:-4][-40:], fill=(255, 255, 0))
sheet.save(out)
print(len(files), 'images')
