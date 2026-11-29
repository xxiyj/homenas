# HomeNAS development entry

- The maintained implementation is Rust in `native/`, with shared web assets in `public/` and the embedded city dataset in `src/data/`.
- The only supported user launch/distribution entry is `artifacts/HomeNAS.exe`. `HomeNAS.cmd` and `npm start` are convenience launchers for that EXE.
- Build from the project root using `scripts/package-native.ps1`; preserve static CRT and embedded SQLite/assets.
- Retired JavaScript backends/tests, old Node service installers, and recovery scripts are physically archived in `legacy/`; its old documents and commands are historical reference only. Do not resume Node backend development or enable the old WinSW service unless explicitly requested.
- Current architecture and layered verification are documented in root `MODULES.md` and `VALIDATION.md`. The files with the same names under `legacy/` describe the retired Node implementation.
- Legacy snapshots are recorded in `backups/latest-legacy.json`; these contain private local configuration and must not be published.
- Never delete or migrate old business data automatically. Rust uses an independent `%LOCALAPPDATA%/HomeNAS-Rust` profile.
- Candidate release/manual acceptance limitations are documented in `native/README.md` and `artifacts/HomeNAS.verification.json`.
