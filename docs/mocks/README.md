# Fruit Basket — Mulberry and Olive mockups

Desktop and phone mockups for Mulberry (No. 8, SNES) and Olive (No. 9, Game Boy and
Game Boy Color). 16 screens: desktop game window 1280×800, phone 390×844 and 844×390.

## What's in here

- `standalone/` — every screen, runnable locally. `index.html` lists them.
  `support.js` is the Design-component runtime. No image assets; everything is inline.
- `source/project/` — the exact files on the canvas. `canvas.json` is the board layout.
  `ds/fruit-basket/tokens.json` is the design-system token copy.

## Run

    cd standalone
    python3 -m http.server 8000
    # open http://localhost:8000/

Fonts (Archivo, Source Serif 4, IBM Plex Mono, Silkscreen) load from Google Fonts.

## Screens

- Mulberry desktop: Playing, Paused, Controls (key mapping, players 1 and 2).
- Mulberry phone: Library, Playing, Paused, Playing (landscape), Paused (landscape).
- Olive desktop: Playing, Paused, Palette (live preview).
- Olive phone: Library (All / Game Boy / Color), Playing, Paused, Playing (landscape),
  Paused (landscape).

## Decisions

- Whole-number scaling. Desktop: SNES 3× (768×672), GB 4× (640×576). Phone, in device
  pixels at 3×: SNES 4× portrait / 5× landscape, GB 6× portrait / 8× landscape.
- Mulberry: 8:7 square pixels by default with a 4:3 TV option; `[CHIP] · battery save`
  line for enhancement-chip carts; saves are .srm.
- Olive: four shades for Game Boy games — Pea soup (default), Pocket, Backlight, Paper.
  Backlight is an invented palette. Game Boy Color games keep their own colours.
  Palette applies to this game or every Game Boy game. Cartridge clock follows the device.
- Same pause pattern as the other fruits: side panel on desktop and phone landscape,
  bottom sheet in phone portrait. Silkscreen only for the fruit name and number.
- No marks on game screens (rule 4).

## Placeholders

[SNES game N], [GB game N], [GBC game N], [GAME CODE], [CHIP], [VERSION], [HH:MM], [DATE],
[CONTROLLER].

## Mulberry deviations

- Desktop library, chip tabs (2026-10-06, fruit-basket v0.5.0 system tags): no Mulberry board
  shows them. After ALL / RECENT / FAVOURITES the head lists one tab per enhancement chip found
  in the library (SA-1, S-DD1, DSP-1, SPC7110, SuperFX; plain cartridges have none), drawn like
  the existing head tabs. The pattern is Olive's phone library (All / Game Boy / Color). A chip
  tab is ALL filtered to that chip and isn't remembered across runs.
