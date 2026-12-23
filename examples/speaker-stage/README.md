# Speaker Stage sample setup

This setup uses the files in `samples/` with the native Bevry fork filters:

- `face_crop`: YuNet face detection, landmark-centered eased crop that always preserves the source aspect ratio, and face data keys `stage.face.<source>.*`. It only cuts pixels away and zooms; it never stretches, bends, or squishes the person. `mode = "sitting"` (default; `follow` loads here) is relaxed and corrects small movements over seconds; `mode = "standing"` is responsive; `mode = "locked"` keeps the first face crop. Face crop is its own filter: background removal (`matte`), circle/shape mask, spectrum, and color correction are separate filters in the source's Filters dialog.
- `shape_mask`: a full-frame pixel-space circle on the face source, displayed in a square scene item with `fit = "cover"`. Cover scaling is uniform: it crops the sides and maps the circle to a perfect circle that matches the spectrum ring without distorting the face.
- `spectrum`: mixer FFT bars around the face or avatar.
- `matte`: background removal with a probability `threshold`, used only by full-frame video scenes, not by the floating face circle. The sample setups use MODNet (`backend = "modnet"`, Apache-2.0, 320×192 letterboxed 16:9 capture) at 30 fps with temporal 1.0, feather 0.06, and threshold 0.60; the larger capture and threshold keep only the person and limbs cleanly without the wall/poster halo of the rejected Vision backend. The engine starts `sidecar/apple/modnet_onnx_service.py` through `uv` with ONNX Runtime and falls back to tract if unavailable. MODNet is now the default matte backend and its protocol defaults are 30 fps and temporal 1.0, so new matte filters are realtime by default; PP-HumanSeg remains available as `backend = "pphumanseg"`. The Apple Vision matte backend was rejected and removed.
- `speaker`, `reading`, `avatar`: the stock sample scenes, switchable in Isocast.

In the `Isocast (Bevry).app` editor, right-click a source (or use its mixer menu) and choose Filters to edit the picture and sound without editing setup files. Effect Filters holds the video filters (face crop, matte, audio spectrum, circle/shape mask, color correction and the rest); add, enable/disable, reorder, remove, or reset them there, with schema-built fields and dropdowns (Matte → Backend, Face crop → Mode: Sitting / Standing / Locked). Subtitles are a microphone Audio Filter: add Subtitles to a microphone source, choose ASR engine (Whisper / Trelis), translation backend (OPUS-MT / Foundation), and languages, and the app runs the local caption sidecar for that microphone. Captions appear as a bottom-center overlay only in scenes showing that microphone (or use text items bound to `caption.<source>.en` / `.id` if you want custom styling).

Apply it to an isolated engine on this machine:

```sh
export ISOCAST_SOCKET=<SCRATCH_VOLUME>/Projects/isocast/stage.sock
export ISOCAST_SETUP=$PWD/examples/speaker-stage/samples.toml
cargo build -p isocast-cli -p isocast-daemon
/Users/balupton/.cargo/target/debug/isocast apply --revision 0 examples/speaker-stage/samples.toml
```

The first short recording can use:

```sh
/Users/balupton/.cargo/target/debug/isocast start --seconds 5 --folder <SCRATCH_VOLUME>/Projects/isocast/recordings
```

On Linux/Fedora, build the release binaries with `cargo build --locked --release -p isocast-cli -p isocast-daemon -p isocast-media`, export `ISOCAST_SOCKET` and `ISOCAST_SETUP`, and use `~/.cargo/target/release/isocast` (or `target/release/isocast`). The sidecar defaults to `~/.cache/isocast/models/` and uses `ffmpeg` when `afconvert`/`avconvert` are absent. See [docs/options-and-hardware.md](../../docs/options-and-hardware.md#framework-13-running-fedora-measured-2026-12-24) for measured Fedora results.

Run the avatar fallback watcher to show a centered avatar when `stage.face.<source>.found` becomes false:

```sh
cd sidecar
uv run isocast-sidecar fallback ../examples/speaker-stage/fallback.json --isocast /Users/balupton/.cargo/target/debug/isocast
```

Set captions with `isocast data set caption.en "..."` and `caption.id`, or run:

```sh
cd sidecar
uv run isocast-sidecar play ../samples/expected/genesis-captions.json --isocast /Users/balupton/.cargo/target/debug/isocast
```

`dub.toml` shows the dubbing track route. It plays the original reading audio in the program and sends the generated Indonesian `dub` audio source to the reading ISO file with `recording.iso.source_audio.reading = ["dub"]`. On 2026-12-23 the debug engine recorded 3 s (90 frames per file, 0 dropped frames): the manifest listed `READING-dub.mov` with `audio: ["dub"]` and the program file with `audio: ["program"]`.

## Floating face circle and live toggles

`floating.toml` makes a single-speaker floating circle from the Genesis reading sample. The circle is only a face crop and circular mask over the original video background: it does not remove the background and does not add a halo. The `floating` and `multi` scenes never stretch a person: face crops keep the source aspect ratio and circles use uniform cover scaling. A separate `full-reading` source has `matte` followed by `face_crop` and is used only by the `full` scene, the full-frame video option. With `background_removal` and `face_crop` both on, the full scene combines human-only background removal with the face crop/zoom; turning `face_crop` off shows the full frame with background removal only, and turning `background_removal` off keeps the zoom over the original background. A 700 px 64-bar spectrum ring surrounds the 520 px circle. Bilingual captions, a muted Indonesian dub source, and the centered avatar fallback complete the scene.

Expected frames:

- `samples/expected/floating-face.jpg`: floating circle with face crop, original background, and perimeter spectrum.
- `samples/expected/floating-avatar.jpg`: avatar fallback when no face is held; it covers the circle and keeps the spectrum ring.
- `samples/expected/floating-full-matte.jpg`: `full` scene with background removal combined with face crop/zoom.
- `samples/expected/floating-full-matte-wide.jpg`: `full` scene with face crop toggled off, showing background removal only.

Release measurement for the default MODNet full scene on 2026-12-23 (final fork build with 320×192 capture, threshold 0.60, and frame-aligned matte): 9.0 s recording produced 270 frames per file (reading ISO, background ISO, program), 0 dropped frames, and 0 audio dropouts. The engine daemon used about 26% of one core and about 203 MB RSS; the MODNet helper used about 366% CPU (multi-threaded ONNX Runtime) and about 142 MB RSS. Keep this cost in mind when the full-video matte toggle is on.

Start the live toggle panel after applying `floating.toml`:

```sh
cd sidecar
uv run isocast-sidecar stage ../examples/speaker-stage/floating-toggles.json --isocast /Users/balupton/.cargo/target/release/isocast --port 8787
```

Open `http://127.0.0.1:8787/`. The panel controls these live toggles:

| Toggle | Effect |
| --- | --- |
| `floating_face` | Show or hide the floating face circle and its spectrum ring. |
| `avatar_fallback` | Let the circular avatar cover the circle when the face is lost. |
| `face_crop` | Enable or disable the `face_crop` filter on both the floating circle source and the `full-reading` source (face zoom in the full scene). |
| `background_removal` | Enable or disable the `matte` filter on the `full-reading` source used by the `full` scene only. |
| `original_subtitles` | Show or hide `caption-en` in the floating and full scenes. |
| `translated_subtitles` | Show or hide `caption-id` in the floating and full scenes. |
| `dubbing` | Unmute or mute the Indonesian dub audio source. |
| `dub_replaces_original` | Mute the original reading dialogue while dubbing is on. |

The API is local-only: `GET /api/state`, `POST /api/toggle?id=NAME&on=1|0`. The panel polls `stage.face.<source>.found` every 250 ms. While a face is missing, the avatar is drawn above the still-visible source circle. Keeping the source on screen lets the face tracker keep receiving frames: on 2026-12-23 a release run restored the face and hid the avatar 0.26 s after the detection threshold was reset. Disabling `avatar_fallback` hides only the avatar and leaves the source circle visible.

The sample setup is a test composition, not a performance recommendation. Use `/Users/balupton/.cargo/target/release/isocast` for performance measurements.

## Multi-speaker floating stage

`multi.toml` places two floating circular speakers side by side. Each has its own `face_crop`, circular mask, color palette, and audio-driven spectrum ring. It keeps the original video background in both circles; it does not use `matte`. Four text items bind to `caption.a.en`, `caption.a.id`, `caption.b.en`, and `caption.b.id`. The program records `speaker-a`, `speaker-b`, `dub-a`, and `dub-b`. ISO files `SPEAKER-A-iso.mov` and `SPEAKER-B-iso.mov` record the two camera sources; `dub.toml` keeps the ISO dub-routing example, because an ISO `source_audio` mapping locks that source's files during recording and would prevent live dub clip replacement.

`multi.toml` also has a `multi-full` scene (switch with `isocast scene multi-full --cut`) that shows both speakers as full-frame background-removed cutouts using `full-a`/`full-b` sources (MODNet + `face_crop` + `dim`), each fitted into a 16:9 cell (880×495) over the background with both caption pairs underneath; `background_removal` toggles the matte filters on those two sources and `face_crop` toggles their face crops alongside the floating sources. On the release engine, a 9 s run with live `background_removal` off/on recorded 270 frames per file with 0 drops and 0 audio dropouts; daemon about 63% CPU / 258 MB RSS and each MODNet helper about 210–228% CPU / 139–142 MB RSS. Frame-aligned matte kept cutouts clean through fast motion without halo patches.

The stock `samples/speaker-sample-720p.m4v` used for speaker A has near-silent audio (RMS about 0.005), so its captions are empty unless another audio-bearing fixture is used. In a two-speaker live validation run, pointing speaker A at the reading sample made both shared-backend caption/dub tracks work.

`multi-toggles.json` exposes `floating_face_a`, `floating_face_b`, `avatar_fallback_a`, `avatar_fallback_b`, shared `face_crop`, shared caption toggles, `active_speaker_focus`, `dubbing`, and `dub_replaces_original`, plus a `live` list that starts one live caption/dub track each for `speaker-a`/`dub-a` (voice `nina`) and `speaker-b`/`dub-b` (voice `omar`). Each speaker and ring source also has a disabled `dim` color-correction filter; while live audio is active on one source, StageController enables `dim` on the other speaker's circle and ring so the person speaking stays bright and the other is muted to about 72% opacity and lower saturation. `active_speaker_focus` toggles this emphasis; when no live pipeline runs or all sources are silent, nobody is dimmed. Start its panel on another port:

```sh
cd sidecar
uv run isocast-sidecar stage ../examples/speaker-stage/multi-toggles.json --isocast /Users/balupton/.cargo/target/release/isocast --port 8788 --live --work <SCRATCH_VOLUME>/Projects/isocast/live-multi
```

`floating.toml` also runs live captions, translation, and dubbing with `stage ... --live --audio-target reading`; live dubbing defaults to open-weight ArboTTS (`--dub-engine arbo`, `--dub-voice nina` female or `omar` male), and the multi live list uses `nina` for Speaker A and `omar` for Speaker B. macOS `say` (`--dub-engine say --dub-voice Damayanti`) and Siri (`--dub-engine siri`) remain optional. See `sidecar/README.md`, `sidecar/tts/README.md`, and `samples/expected/live-pipeline.md`.

Expected frames are `samples/expected/multi.jpg` (both face circles) and `samples/expected/multi-avatar-b.jpg` (avatar fallback for speaker B while speaker A keeps the face circle). In a release run on the M1 Mac mini on 2026-12-23, every toggle changed the setup as expected; raising only speaker B's face threshold showed its avatar while speaker A kept its face circle, and resetting the threshold restored speaker B in 0.51 s. A clean 12 s release recording produced 360 frames and 0 dropped frames for each of the two ISO files and the program file, with 0 audio dropouts, about 39–43% of one CPU core, and about 208–218 MB resident memory (final release build).

## Shared-microphone stage

`shared-mic.toml` puts both floating circles on one shared microphone instead of per-speaker audio tracks. The two camera-style sources keep their own video with muted audio; an audio-only `shared-mic` source plays `samples/shared-mic-conversation.wav` (a 48 kHz synthetic two-voice conversation generated with ArboTTS Nina and Omar: “Hello everyone, welcome to the show.”, “Thanks for having me today.”, “Today we are testing shared microphone captions.”, “Each caption should match its speaker.”, “Let us check that every voice is recognized.”). Program audio records `shared-mic`, `dub-a`, and `dub-b`; the rings' spectrum filters analyze `shared-mic`.

`shared-mic-toggles.json` has the same toggles, face rules, active-speaker rules, and dub audio rule (`shared-mic` mutes when `dubbing` and `dub_replaces_original` are both on), plus a `shared_mic` block instead of a per-source `live` list. `LiveSharedMicCaptioner` runs realtime ECAPA speaker diarization per utterance, routes captions/translations to `caption.a.*` / `caption.b.*`, dubs through Nina for Speaker A and Omar for Speaker B, and switches active-speaker dimming. Speaker slots are assigned in first-heard order.

```sh
export ISOCAST_SOCKET=/path/to/engine.sock ISOCAST_SETUP=/path/to/setup.toml
isocast apply --revision 0 examples/speaker-stage/shared-mic.toml
sidecar/.venv/bin/isocast-sidecar stage examples/speaker-stage/shared-mic-toggles.json \
  --isocast /Applications/Isocast.app/Contents/MacOS/isocast --port 8787 --live \
  --work <SCRATCH_VOLUME>/Projects/isocast/live-shared
```

Use `--isocast "$HOME/Applications/Isocast (Bevry).app/Contents/MacOS/isocast"` for the fork app build. See `sidecar/trelis/README.md` for the diarization model notes and `samples/expected/live-pipeline.md` for measured runs.
