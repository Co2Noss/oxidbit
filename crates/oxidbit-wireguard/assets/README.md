# Wintun asset

`wintun.dll` is the unmodified AMD64 prebuilt binary from **Wintun 0.14.1** by WireGuard LLC.

- Download: https://www.wintun.net/builds/wintun-0.14.1.zip
- Product page: https://www.wintun.net/
- ZIP SHA-256: `07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51`
- `bin/amd64/wintun.dll` SHA-256: `e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce`
- File size: 427,552 bytes

`wintun-LICENSE.txt` is the unmodified `LICENSE.txt` from the same ZIP archive (line endings converted to LF). It is the **Prebuilt Binaries License**, not the GPL-2.0 license of the Wintun source code. Keep this notice with the DLL when you redistribute OxidBit.

OxidBit embeds `wintun.dll` at compile time and calls it only through the Wintun API (`wintun.h`).
