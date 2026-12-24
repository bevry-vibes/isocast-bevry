# Speaker Stage sample setups

These setups use the files in `samples/` with the native Bevry fork filters and the native speech subsystem. No Python, `uv`, sidecar process, HTTP panel, toggle JSON, or `dub` media source is used.

- `face_crop`: YuNet face detection, landmark-centred eased crop that preserves the source aspect ratio, and face data keys `stage.face.<source>.*`. It only crops and zooms; it never stretches or bends a person. `mode = "sitting"` (default) is relaxed, `standing` is responsive, and `locked` holds the first crop.
- `shape_mask`: a pixel-space circle in a square scene item with `fit = "cover"`; cover scaling is uniform, so the circle stays circular.
- `spectrum`: mixer FFT bars around the face or avatar.
- `matte`: in-process native MODNet background removal through the engine's ONNX runtime (tract); PP-HumanSeg remains available as `backend = "pphumanseg"`. The default is MODNet at 30 fps with temporal smoothing 1.0; the samples use threshold 0.60 and feather 0.06.
- `subtitles` audio filter: the engine-side caption pipeline. `source_language`, `target_language` (`en`, `id`, or `none` to skip translation), `asr_engine`, `translator_backend`, plus `embed_container` (embedded tx3g timed-text tracks in MOV/MP4/M4V recordings) and `embed_file` (SRT sidecars named `<stem>.srt` or `<stem>.<lang>.srt`). `diarize = true` with `speaker_count`/`diarizer_threshold` publishes per-speaker cues (`caption.<source>.s<N>.<language>`) plus the mixed `caption.<source>.<language>` key; a `subtitles` source chooses `speaker = 1`/`2` (or leaves it unset for the mixed key).
- `dubbing` audio filter: ASR, optional translation and native ArboTTS synthesis into the engine's dub bus. `diarize = true` with `speaker_count`/`diarizer_threshold` clusters shared-microphone speakers with ECAPA; `speaker = 1`/`2` routes that filter to one speaker slot, giving each speaker their own dub track and voice. `separate_track = true` adds a native dub audio track to recordings and Enhanced RTMP streams; `replace_original = true` mutes the source's original dialogue in the program mix while keeping the separate track.
- `subtitles` source kind (Add Source -> Subtitles, or `kind = "subtitles"` in TOML): a styled live caption textbox referencing an audio source and filter plus a language. Position, size and crop belong to its scene item; font, outline, shadow, background, alignment, wrap width, padding and line height belong to the source.

## Files

- `floating.toml`: single floating circle with face crop, shape mask, spectrum ring, two subtitle textboxes (English and Indonesian) and a native dubbing filter (ArboTTS Nina, separate track). `full` adds in-process MODNet matte plus face crop.
- `multi.toml`: two speakers, each with its own subtitle textboxes and dubbing filter (Nina for speaker A, Omar for speaker B), plus the full-frame matte scene.
- `shared-mic.toml`: one shared microphone source with Indonesian to English subtitles and dubbing. `diarize = true` with `speaker_count = 2` clusters live utterances with ECAPA; four subtitle textboxes show speaker 1 and speaker 2 captions, and two dubbing filters route speaker 1 to Nina and speaker 2 to Omar as separate dub tracks. The speaker and ring sources carry enabled `color_correction` filters with `focus_speaker = 1`/`2` and `focus_source = "shared-mic"`, so the inactive speaker and ring dim while the other diarized slot speaks and clear when nobody speaks.
- `dub.toml`: a minimal dubbing example where the dub replaces the original dialogue (`replace_original = true`) and still writes a separate dub track.
- `samples.toml`: the original sample scenes with the native visual filters.

## Running locally

Open the fork app (`Isocast (Bevry).app`) or drive an isolated engine:

```sh
export ISOCAST_SOCKET=<SCRATCH_VOLUME>/Projects/isocast/stage.sock
export ISOCAST_CACHE_DIR=<SCRATCH_VOLUME>/Projects/isocast
cargo build -p isocast-cli -p isocast-daemon
/Users/balupton/.cargo/target/debug/isocast apply --revision 0 examples/speaker-stage/floating.toml
/Users/balupton/.cargo/target/debug/isocast scene floating --cut
/Users/balupton/.cargo/target/debug/isocast engine start
```

Model files stay outside the repository in the model cache (`ISOCAST_CACHE_DIR`, `XDG_CACHE_HOME`, or `~/Library/Caches/dev.isocast.bevry/models` on macOS). The native whisper.cpp, ONNX Runtime, ArboTTS and OPUS-MT backends are selected automatically when their libraries and cached models are present. On macOS install whisper.cpp and ONNX Runtime or point `ISOCAST_ONNXRUNTIME_LIB` at `libonnxruntime.dylib`. Model status is shown in `isocast status --json` under `engine.speech` and in Settings -> Advanced -> Speech models and pipelines.

Offline operations share the same native crate:

```sh
isocast speech models
isocast speech transcribe clip.wav --language en
isocast speech translate "Hello everyone" --from en --to id
isocast speech speak "Halo semua" --voice nina --output hello.wav
isocast speech diarize ../../samples/shared-mic-conversation.wav --language id
```

The dubbing and caption filters tap the source before the program mix, so replacing the original dialogue or adding a dub track never feeds back into recognition. Captions are published as timed cues and `caption.<source>.en` / `.id` keys; explicit `subtitles` sources draw them without auto-creating scene items or overlay duplicates. `isocast speech diarize` and the `speech_diarize` method use the same native ECAPA embedder and online clustering offline; the engine speech worker now runs it live for diarized shared-microphone captions, dubs and active-speaker focus (`speaker.<source>.active` and `speaker.active` data keys).
