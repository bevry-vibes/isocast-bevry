* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798162253951-isocast-face-crop-zoom-presets.companion.md](1798162253951-isocast-face-crop-zoom-presets.companion.md)

# Face Crop zoom presets plan (2026-12-25)

## Objective

Add an easier **Zoom** dropdown to the **Face Crop** filter with typical shot-size presets named by the furthest body part included, plus **Custom** fine-tuning:

- Eyes
- Neck
- Shoulders
- Bust
- Hips
- Knees
- Toes
- Custom

Selecting a preset configures the crop immediately. Selecting **Custom** exposes the numeric face-size control and retains whatever preset/value was active before Custom was selected as its starting custom value (so switching from a preset to Custom never jumps to an unrelated default). Existing setups without the new field keep their current `face_fraction` as Custom.

## Decisions

- Protocol: add `FaceCropZoom` (`eyes`, `neck`, `shoulders`, `bust`, `hips`, `knees`, `toes`, `custom`) with `#[serde(default)]` = `custom` and a `fraction()` mapping:
  - Eyes 2.5, Neck 0.8, Shoulders 0.6, Bust 0.45, Hips 0.28, Knees 0.16, Toes 0.07.
- Add `zoom: FaceCropZoom` to `FaceCropFilter`. Engine resolves the active face fraction with `FaceCropFilter::effective_face_fraction()`: presets use their constant fraction; `custom` uses `face_fraction`. This keeps legacy setups (default `custom`) unchanged and makes hand-written setups with `zoom = "toes"` work without repeating the numeric value.
- Widen Face Crop's `face_fraction` validation and engine clamp from 0.1..0.9 to 0.05..3.0 so tight presets (Eyes) and wide presets (Toes) are valid while keeping the field validated; fix the width lower bound in `face_crop_target_at` to use the normalized face width rather than its height-unit width so tight presets can zoom past face width.
- Rune: render the `zoom` choice first in Face Crop properties. Selecting a preset writes both `zoom` and `face_fraction` = preset value; selecting `custom` sets `face_fraction` to the prior preset's value (if a preset was active) and writes `zoom = "custom"`, so the custom fine-tune starts at whatever mode was active before Custom. Show the numeric Face size field only when `zoom` is `custom` (or absent/legacy).
- Keep Face Video's own face size behavior unchanged. Update docs/reference output, installed app, tests and plan companion.

## Workstreams

- [x] Protocol: `FaceCropZoom` enum/fractions, `FaceCropFilter.zoom` field/default/range/effective fraction method, validation and unit tests.
- [x] Engine: use `effective_face_fraction()` for Face Crop tracker and widen `face_crop_target_at` clamp; unit tests.
- [x] Rune: Zoom dropdown, conditional Face size field, preset/custom write behavior, grouping order and interaction tests (including custom retaining previous preset value).
- [x] Docs/examples/reference docs and live sample verification in the installed app.
- [x] Tests, clippy, build/install, companion refresh and commit.

## Evidence / state

- Installed app rebuilt with `scripts/bevry-app.sh`: version `0.0.16`, build `1798163093` at `~/Applications/Isocast (Bevry).app`. The live collection loads without error; `full-reading-2` Face Crop reads back `zoom = "custom"`, `face_fraction = 0.62` unchanged, and a live BG-Remove Video program frame with captions was captured at `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-installed-floating/bg-facecrop-final.jpg`.
- Isolated release-daemon preset renders in `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-face-zoom/` (`eyes.jpg`, `shoulders.jpg`, `hips.jpg`, `toes.jpg`) confirm Eyes zooms tightly while Shoulders/Hips/Toes widen progressively using the preset fractions.
- Tests: protocol `200` passed; engine `358` passed (`3` ignored); Rune `150` passed. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --offline` and `scripts/reference-docs.py --check` are clean.
- Companion refreshed with `ai-export companion --no-titles` from session `ses_d59c61f44ffeYnyB25bgn6Omz5`; the previous bugs-plan companion also includes its final response now.
