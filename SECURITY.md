# Security

Please report a security problem privately, with the **Report a vulnerability** button on this
repository's **Security** tab, rather than in a public issue.

Mulberry reads files it cannot trust: cartridge images (`.sfc`, `.smc`), zip archives, battery
saves (`.srm`, including the SPC7110 clock), save states and per-game controls files
(`.controls.toml`). A crash, hang or memory error that a crafted file can cause is worth
reporting.
