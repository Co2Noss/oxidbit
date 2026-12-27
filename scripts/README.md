# OxidBit helper scripts

Run these from PowerShell in the repository root. None of them needs administrator rights.

| Script | What it does |
| --- | --- |
| `.\scripts\build-release.ps1` | Builds the OxidBit release binary and prints its path. |
| `.\scripts\run-dev.ps1` | Runs the app in debug mode and passes remaining arguments to it. |
| `.\scripts\register-magnet.ps1` | Registers OxidBit for `magnet:` links under `HKCU`. Add `-IncludeTorrent` to also register `.torrent` files. Use `-ExePath <path>` to pick a specific build. |
| `.\scripts\unregister-magnet.ps1` | Removes only the handlers that OxidBit owns. Handlers set by other apps are left alone. |

Examples:

```powershell
.\scripts\build-release.ps1
.\scripts\register-magnet.ps1
Start-Process "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
.\scripts\run-dev.ps1 "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
```

The app also has in-app buttons for magnet registration in Settings. The scripts are a convenience for a fresh build.
