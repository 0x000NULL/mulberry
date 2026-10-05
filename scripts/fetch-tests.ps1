<#
.SYNOPSIS
  Fetch SNES test ROMs into tools/tests (gitignored).

  - PeterLemon/SNES            -> $SNES_TESTS_DIR/PeterLemon       (CPU, SPC700, PPU, DMA, GSU tests)
  - higan/snes-test-roms       -> $SNES_TESTS_DIR/snes-test-roms   (blargg-spc-6, timing and misc suites)
  - SingleStepTests/spc700     -> $SNES_TESTS_DIR/spc700           (SPC700 JSON, ~100 MB)
  - SingleStepTests/65816      -> $SNES_TESTS_DIR/65816            (65816 JSON, 3.2 GB; only with -SingleStep)

.PARAMETER TestsDir
  Defaults to $env:SNES_TESTS_DIR, else <repo>/tools/tests.
#>
[CmdletBinding()]
param(
    [string]$TestsDir = $(if ($env:SNES_TESTS_DIR) { $env:SNES_TESTS_DIR } else { Join-Path $PSScriptRoot '..\tools\tests' }),
    [switch]$SingleStep
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $TestsDir | Out-Null
$TestsDir = (Resolve-Path $TestsDir).Path

function Clone-OrPull($url, $dest) {
    if (Test-Path (Join-Path $dest '.git')) {
        Write-Host "updating $dest"
        git -C $dest pull -q --ff-only
    } else {
        Write-Host "cloning $url -> $dest"
        git clone -q --depth 1 $url $dest
    }
}

Clone-OrPull 'https://github.com/PeterLemon/SNES.git'           (Join-Path $TestsDir 'PeterLemon')
Clone-OrPull 'https://gitlab.com/higan/snes-test-roms.git'      (Join-Path $TestsDir 'snes-test-roms')
Clone-OrPull 'https://github.com/SingleStepTests/spc700.git'    (Join-Path $TestsDir 'spc700')
if ($SingleStep) {
    Clone-OrPull 'https://github.com/SingleStepTests/65816.git' (Join-Path $TestsDir '65816')
}

Write-Host ""
Write-Host "done. set:  `$env:SNES_TESTS_DIR = `"$TestsDir`""
