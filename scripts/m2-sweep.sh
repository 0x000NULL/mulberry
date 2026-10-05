#!/usr/bin/env bash
# Runs the M2 timing / DMA / IRQ test ROMs headless and prints: name, SRAM byte 0, backdrop.
# byuu's tests: SRAM[0] = 00 and backdrop 7c00 (blue) = pass, 001f (red) = fail.
T=tools/tests/snes-test-roms
mkdir -p target/m2
shopt -s nullglob
for f in $T/jonasquinn-test-roms/snestest_082506/*.smc $T/tukuyomi-bsnes-tests/*.smc \
         $T/KungFuFurby-test-ROMs/*.smc $T/Sour/SnesTests/*/*.sfc \
         $T/jonasquinn-test-roms/test_dmavalid_v01/*.smc $T/jonasquinn-test-roms/test_mdrhdma/test_mdrhdma.sfc \
         $T/jonasquinn-test-roms/test_mdrhdma2/test_mdrhdma.sfc $T/jonasquinn-test-roms/test_hdmadisable/*.smc \
         $T/jonasquinn-test-roms/test_hdma/*.smc; do
  n=$(echo "$f" | sed "s|$T/||; s|jonasquinn-test-roms/||; s|/|_|g; s|\.s[mf]c||")
  r=$(timeout 30 target/release/snes-test.exe "$f" --frames 600 --png "target/m2/$n.png" 2>&1 | grep sram | sed 's/.*= \[\(..\).*backdrop = \(....\)/\1 \2/')
  echo "$n ${r:-no-sram}"
done
