# automate.md

Local application of the bevry-vibes skills [automate.md](https://github.com/bevry-vibes/skills/blob/main/automate.md) — see the upstream [local tweaks pattern](https://github.com/bevry-vibes/skills#local-tweaks-pattern).

## this project's tweaks

- The task-specific app for recording permissions is the signed Isocast release app and its bundled Isocast Engine helper. Never grant Screen Recording, Camera, Microphone, System Audio Recording, Accessibility, Input Monitoring, or Full Disk Access to a terminal or a general harness.
- On 2026-12-23 the Isocast Engine `dev.isocast.isocastd` holds these macOS grants: Screen Recording, Camera, Microphone, and System Audio Recording. Check them with `/Applications/Isocast.app/Contents/MacOS/isocast permissions --json`.
- If Screen Recording changes, open System Settings with `isocast permissions --open screen_recording`, then run `isocast restart`. The engine reads the new grant only after a restart.
- Use `isocast permissions --request <permission>` to ask macOS for camera, microphone, or system audio access. The prompt names Isocast Engine, not the terminal.
- Start the signed app with `open -a Isocast` when a permission prompt must name Isocast. Never launch the inner engine binary from a terminal for a first permission request.
- Keep test media in `samples/`. Media sources under the repository need no Screen Recording grant. Do not request extra permissions for tests that can use the sample files.
- Starting Isocast Virtual Camera may activate the macOS Camera Extension. That action needs user approval in System Settings and must not be automated.
- Before any interactive UI automation that could affect the owner's machine, play the three warning beeps and the spoken announcement. Stop when the owner asks. Prefer CLI and engine commands over UI automation.
