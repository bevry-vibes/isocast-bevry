# AGENTS.md

This project conforms to Bevry's skills.
Reference their remote URLs only — do not pull their contents into this file.
When a referenced skill applies with your project's tweaks, the local `<name>.md` file at this repo root references the remote URL and lists the tweaks underneath;
this process is documented in the upstream repo's [local tweaks pattern](https://github.com/bevry-vibes/skills#local-tweaks-pattern).

- https://github.com/bevry-vibes/skills/blob/main/policy.md — **applies**. Check reciprocity with `agent-detect` before agent work.
- [license-tweaks.md](./license-tweaks.md) — **applies**, with this project's tweaks (upstream Isocast is MIT OR Apache-2.0; fork-authored work is RPL-1.5). `LICENSE.md` holds the RPL-1.5 text; `license-tweaks.md` carries the local tweak because APFS is case-insensitive by default. Cargo metadata uses `(MIT OR Apache-2.0) AND RPL-1.5` for mixed crates and `RPL-1.5` for the fork-only `isocast-speech` crate.
- https://github.com/bevry-vibes/skills/blob/main/conventions.md — **applies**. Follow Simplified Technical English, the bevry/base config files, no width wrapping, and tracked `docs/`.
- https://github.com/bevry-vibes/skills/blob/main/secrets.md — **applies**. Keep secrets out of this repository and probe only documented locations.
- https://github.com/bevry-vibes/skills/blob/main/author.md — **applies**. Use the system git identity, fresh `agent-detect` trailers, and unsigned agent commits.
- https://github.com/bevry-vibes/skills/blob/main/commits.md — **applies**. Use Conventional Commits and one logical change per commit.
- https://github.com/bevry-vibes/skills/blob/main/plans.md — **applies**. Keep plans and companions in `.plans/`; maintain companions with `ai-export`.
- https://github.com/bevry-vibes/skills/blob/main/design.md — **applies**. Keep evergreen decisions in `DESIGN.md`.
- [automate.md](./automate.md) — **applies**, with this project's tweaks (Isocast Engine holds the macOS TCC grants; never grant terminal or harness permissions).
- https://github.com/bevry-vibes/skills/blob/main/build.md — **does not apply**. Upstream Isocast owns the app build and release flow in `.github/CONTRIBUTING.md` and `docs/releasing.md`; this fork adds engine features and test tools.
- https://github.com/bevry-vibes/skills/blob/main/python.md — **applies** when Python sidecars or scripts are added. Use `uv`, a `pyproject.toml`, and `uv.lock`; keep model caches outside the repository.
- https://github.com/bevry-vibes/skills/blob/main/powershell.md — **does not apply**. The project has no PowerShell code.
- https://github.com/bevry-vibes/skills/blob/main/zig.md — **does not apply**. The project uses Rust and shell.
- https://github.com/bevry-vibes/skills/blob/main/emdash.md — **does not apply**. The project has no EmDash CMS.
- https://github.com/bevry-vibes/skills/blob/main/cloudflare.md — **does not apply**. The project has no Cloudflare deployment.
- https://github.com/bevry-vibes/skills/blob/main/zcode.md — **does not apply**. The harness is OpenCode.
- https://github.com/bevry-vibes/skills/blob/main/minimax.md — **does not apply**. The project uses no MiniMax model tweaks.

## project rules

- Read [DESIGN.md](DESIGN.md) before changing architecture, licences, permissions, samples, or the effects pipeline.
- This is the Bevry fork of `anomalyco/isocast`. Keep inherited upstream code under MIT OR Apache-2.0. New work in this fork uses RPL-1.5.
- Keep changes small and upstreamable where practical. Do not revert upstream behaviour that existing tests rely on.
- OBS is retired from the capture and effects path. Use Isocast-native sources, filters, canvases, recordings, and streams. A virtual-camera bridge may be tested later only if needed.
- Licence policy: use open-source code and open-weight models. Non-commercial and source-available licences (for example CC-BY-NC, FSL/Fair Source, Sustainable Use License, PolyForm Noncommercial, Commons Clause, BSL) are acceptable for the owner's non-commercial use and must not be filtered out or caveated on licence grounds alone; record the licence as a note. Strict OSI-only screening applies only to code shipped or redistributed in public Bevry projects. Gated weights are usable when access terms and the owner's credentials permit; record the access requirement. Apple Vision stays rejected for matte quality (not licence); NVIDIA SDKs are not used on the M1 target.
- Never grant TCC permissions to a terminal or harness. The signed Isocast app and its Isocast Engine helper hold camera, microphone, screen recording, and system audio grants. Verify with `isocast permissions --json`.
- Test fixtures live in [democratic-analysis](https://github.com/bevry-vibes/democratic-analysis) under `isocast/samples/` (merged with full Git history from the former `isocast-bevry-samples` repository) and are symlinked locally as `samples` (ignored by Git): `samples -> ../democratic-analysis/isocast/samples`. Do not commit sample media to this repository. Full-resolution originals stay outside Git and are reached through ignored symlinks in that samples directory. Do not edit the originals; copy them to a scratch path before transformations.
- Measure on the target M1 Mac mini (16 GB) and mark every unmeasured performance claim. Do not invent benchmarks.
- Keep generated model files, caches, recordings, and any artifact over 1 GB under `$ISOCAST_CACHE_DIR` (default `~/Library/Caches/isocast-bevry/` on macOS), not in the repository or home directories.
- Use `cargo fmt --all --check`, targeted `cargo clippy`, and targeted `cargo test` before you commit.
