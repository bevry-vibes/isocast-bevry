# Speaker Stage sample setup

This setup uses the files in `samples/` with the native Bevry fork filters:

- `matte`: PP-HumanSeg background removal, placed before the crop.
- `face_crop`: YuNet face detection, eased crop, and face data keys `stage.face.<source>.*`.
- `spectrum`: mixer FFT bars around the face or avatar.
- `speaker`, `reading`, `avatar`: the three scenes, switchable in Isocast.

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

Run the avatar fallback watcher to hide a source and show its centered avatar when `stage.face.<source>.found` becomes false:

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

`floating.toml` makes a single-speaker floating circle from the Genesis reading sample. It combines matte, face crop, circular mask, a spectrum ring, bilingual captions, a muted Indonesian dub source, and the avatar fallback item. The face circle is at `samples/expected/floating-face.jpg`; the lost-face avatar is at `samples/expected/floating-avatar.jpg`.

Start the live toggle panel after applying `floating.toml`:

```sh
cd sidecar
uv run isocast-sidecar stage ../examples/speaker-stage/floating-toggles.json --isocast /Users/balupton/.cargo/target/debug/isocast --port 8787
```

Open `http://127.0.0.1:8787/`. The panel controls these live toggles:

| Toggle | Effect |
| --- | --- |
| `floating_face` | Show or hide the floating face circle and its spectrum ring. |
| `avatar_fallback` | Let the centered circular avatar replace the circle when the face is lost. |
| `face_crop` | Enable or disable the `face_crop` filter on the reading source. |
| `background_removal` | Enable or disable the `matte` filter on the reading source. |
| `original_subtitles` | Show or hide `caption-en`. |
| `translated_subtitles` | Show or hide `caption-id`. |
| `dubbing` | Unmute or mute the Indonesian dub audio source. |
| `dub_replaces_original` | Mute the original reading dialogue while dubbing is on. |

The API is local-only: `GET /api/state`, `POST /api/toggle?id=NAME&on=1|0`. The watcher polls `stage.face.reading.found` every 250 ms. On 2026-12-23 every toggle changed the setup as expected, and a threshold-based face-loss test changed `speaker-circle` from visible to hidden, showed `avatar-fallback`, and restored the face after the threshold reset.

The sample setup is a test composition, not a performance recommendation. The debug engine is slower than a release build.
