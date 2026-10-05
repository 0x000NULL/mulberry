<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/branding/logo/png/mulberry-lockup-night@2x.png">
  <img src="docs/branding/logo/png/mulberry-lockup@2x.png" alt="Mulberry">
</picture>

# Mulberry

Mulberry is a from-scratch, cycle-accurate SNES / Super Famicom emulator in Rust, Fruit Basket
No. 8. One berry made of dozens of small ones, the way a screen is made of tiles. It is built
clean-room from fullsnes, the SNESdev Wiki and the public test ROMs, and it plays cartridge
images only. No BIOS or firmware is needed.

Mulberry is growing: there is no release yet. `PROGRESS.md` says where it stands.

## Building

```powershell
cargo build --release -p snes-frontend
target/release/mulberry --headless --frames 600 --dump-screen out.png game.sfc
```

## Licence

MIT. See `LICENSE`.
