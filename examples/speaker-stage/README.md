# Speaker Stage sample setups

These setups use the files in `samples/` with the native Bevry fork effects and the native speech subsystem. No Python, `uv`, sidecar process, HTTP panel, toggle JSON, or `dub` media source is used.

## Video filters

- `background_processing` (Add Filter -> **Background Processing**): in-process native MODNet matting through the engine's ONNX runtime (tract); PP-HumanSeg remains available as `backend = "pphumanseg"`. `mode = "remove"` (default) is Background Removal; `mode = "blur"` is Background Blur with `blur` radius (default `0.005`). Legacy `kind = "background_removal"` and `kind = "matte"` setups still load through deserialization aliases. The default is MODNet at 30 fps with temporal smoothing 1.0; the samples use threshold 0.60 and feather 0.06.
- `floating_face` (**Face Video**): the combined square derived source with shared bounds for **Face Detection** (`face_model = "builtin" | "desert_ant"`, **Face Lookup** using `avatar` as the reference so different avatars isolate different people, **Face Crop**, and **Fallback to Face Avatar if Face Missing** with a 3 s default `fallback_hold_ms` grace), **Face Avatar** (also shown when detection is off or missing), **Circle Crop** (`circle_crop`, `radius` with the crop fitted from circle top to bottom), optional **Circle Border** (`border`, `border_width`, `border_color`) and **Radial Audio Spectrum** (`spectrum`, `audio_source`, `bars`, `bar_length`, `bar_width`, `rotation`, `glow`, colors and `opacity`). The output is square; avatar contain-fit and face-crop pixel-square fit never stretch or squish the picture, and the spectrum starts at the circle edge and stays inside the square. It references an existing non-derived video source and shares its frame slot.
- `face_crop` (**Face Crop**): YuNet face detection, landmark-centred eased crop that preserves the source aspect ratio, and face data keys `stage.face.<source>.*`. It only crops and zooms; it never stretches or bends a person. A **Zoom** dropdown offers Eyes, Neck, Shoulders, Bust, Hips, Knees and Toes presets; **Custom** exposes the numeric face size and keeps the prior preset's value as its starting point (legacy setups default to Custom with their existing `face_fraction`). `mode = "sitting"` (default) is relaxed, `standing` is responsive, and `locked` holds the first crop. It remains offered in Add Filter for full-frame scenes such as BG-Remove Video.
- Legacy standalone `face_avatar` (**Face Avatar Fallback**), `circle_spectrum` (**Circle & Spectrum**), standalone `floating_face` filter and `spectrum` still load in old setups but are hidden from the Rune Add Filter menu; use a derived Face Video source instead.
- `shape_mask` remains available as the generic upstream shape/gradient mask suite.

## Audio Spectrum source

`audio_spectrum` (Add Source -> **Audio Spectrum**) selects an existing audio source or `"program"`, then renders one or more live spectrum layers on a transparent canvas at the canvas rate. `spectra` is an array of layer options; each has `style = "bars" | "mirrored" | "horizontal" | "wave" | "circular"`, `bars`, `bar_width`, `bar_length`, `inner_radius`, `rotation`, `glow`, `color_low`, `color_high` and `opacity`. `width` and `height` default to the canvas size. In Rune, Properties shows the audio-source picker and an editable layer list (add, remove, reorder, style and settings).

## Speech and subtitles

- Speech source kind (`kind = "speech"`, Add Source -> **Audio Subtitles & Dubbing**): selects one existing non-speech audio source via `source` and owns the shared native speech pipeline settings (`asr_engine`, `translator_backend`, `source_language`, and optional `diarize`, `speaker_count`, `diarizer_threshold`). Optional nested `subtitles` output settings (`target_language`, `embed_stream_container`, `embed_record_container`, `embed_file`) and `dubbing` output settings (`target_language`, `tts_engine`, `voice`, optional `speaker`) share recognition, translation and diarization in one pipeline. The source appears in the Audio Mixer; its audio feed carries synthesized dub speech when dubbing is enabled, and it is added to the program mix when created from Add Source. Multiple speech sources over the same audio source share one worker/tap.
- `subtitles` source kind (Add Source -> **Subtitles**, or `kind = "subtitles"` in TOML): a styled live caption textbox referencing a speech source id (`source`) and `language`. It is selectable when the speech source has subtitles enabled. Caption cues publish `caption.<speech-source>.<language>` (and per-speaker keys when diarized); a `subtitles` source chooses `speaker = 1`/`2` or leaves it unset for the mixed key. Position, size and crop belong to its scene item; new subtitle items default to full viewport width with a free aspect ratio (`fit = "stretch"`), and legacy fit-none items migrate to stretch boxes. Text is rendered at the item's box dimensions. Font, outline, shadow, background, alignment, padding and max font size belong to the source.
- `dubbing` output uses ASR, optional translation and native ArboTTS synthesis into the engine's dub bus; the Audio Subtitles & Dubbing source is already its own Audio Mixer track and no extra separate recording/stream track is added. `diarize = true` with `speaker_count`/`diarizer_threshold` clusters shared-microphone speakers with ECAPA; `speaker = 1`/`2` routes only that speaker slot to the speech source's dub audio. Rune's Dub Generation shows a disabled **Retain Background Audio** control: retaining non-vocal background audio needs vocal removal and timestamped mixing, a documented future stretch goal.
- The old `subtitles` and `dubbing` audio filters were removed; subtitles and dubbing now share the speech source pipeline.

## Files

- `floating.toml`: two derived **Face Video** sources (`floating-reading` and `floating-source`, sharing `reading`'s capture), with Face Lookup against `samples/avatar.jpeg`, border and radial spectrum from the reading source; plus two subtitle textboxes (English and Indonesian) fed by a speech source and a native dubbing output (ArboTTS Nina). The `full` scene adds Background Processing removal plus Face Crop.
- `multi.toml`: two speakers with the legacy `face_crop`/`face_avatar`/`circle_spectrum` chain plus their own subtitle textboxes and speech source with dubbing (Nina for speaker A, Omar for speaker B), and the full-frame background-processing scene (legacy sample kept loadable).
- `shared-mic.toml`: one shared microphone source with Indonesian to English subtitles and dubbing. `diarize = true` with `speaker_count = 2` clusters live utterances with ECAPA; four subtitle textboxes show speaker 1 and speaker 2 captions, and two speech sources route speaker 1 to Nina and speaker 2 to Omar as their own Audio Mixer tracks. The speaker visuals carry `circle_spectrum` and enabled `color_correction` filters with `focus_speaker`/`focus_source`, dimming the inactive speaker while the other diarized slot speaks and clearing when nobody speaks.
- `dub.toml`: a minimal dubbing example with a speech source whose synthesized dub plays through its own Audio Mixer track.
- `samples.toml`: the original sample scenes with the streamlined visual filters and Audio Spectrum sources using arrays of circular and mirrored layers.

## Running locally

Open the fork app (`Isocast (Bevry).app`) or drive an isolated engine:

```sh
export ISOCAST_SOCKET=<SCRATCH_VOLUME>/Cache/isocast-bevry/stage.sock
export ISOCAST_CACHE_DIR=<SCRATCH_VOLUME>/Cache/isocast-bevry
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

The speech worker taps the selected underlying audio source before the program mix, so replacing the original dialogue or adding a dub track never feeds back into recognition. Captions are published as timed cues and `caption.<speech-source>.en` / `.id` keys; explicit `subtitles` sources draw them without auto-creating scene items or overlay duplicates. `isocast speech diarize` and the `speech_diarize` method use the same native ECAPA embedder and online clustering offline; the engine speech worker runs it live for diarized shared-microphone captions, dubs and active-speaker focus (`speaker.<source>.active` and `speaker.active` data keys).

Audio Mixer rows show audio-only sources in every scene unless `audio.follow_scene = true`; a follow-scene source is listed only while the current/preview scene shows it.
