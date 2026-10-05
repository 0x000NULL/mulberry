"""Diff byuu's test_hdmatiming SRAM results (snes-test --sram 96 output on stdin) against its compdata."""
import re, sys
line = [l for l in sys.stdin if l.startswith('sram[')][0]
got = [int(x, 16) for x in re.findall(r'[0-9a-f]{2}', line.split('= [')[1].split(']')[0])]
comp = [0x014e,0x0028,0x0001,0x0101, 0x0006,0x0035,0x0001,0xaaaa, 0x0078,0x00b1,0x0002,0xa9a9,
        0x001b,0x0049,0x0001,0x0080, 0x00a2,0x00d0,0x0002,0x0081, 0x0078,0x00b1,0x0002,0x0000,
        0x011c,0x00a9,0x00d8,0x0002, 0x0129,0x00a9,0x00d8,0x0002,
        0x005e,0x0097,0x0003,0x0000, 0x0060,0x0099,0x0003,0x0000, 0x0065,0x009e,0x0003,0x0000, 0x0069,0x00a1,0x0003,0x0000]
names = ["no xfer, no load", "no xfer, load", "xfer, no load", "xfer, load", "load + indirect", "indirect xfer",
         "position 1", "position 2", "during DMA 1", "during DMA 2", "during DMA 3", "during DMA 4"]
for k in range(len(names)):
    g = [got[2*(4*k+i)] | got[2*(4*k+i)+1] << 8 for i in range(4)]
    w = comp[4*k:4*k+4]
    print(f"{names[k]:18}", ' '.join('%04x' % x for x in g), '| want', ' '.join('%04x' % x for x in w), '' if g == w else ' <<')
