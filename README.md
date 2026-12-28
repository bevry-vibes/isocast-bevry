# Isocast

**A free, open-source OBS alternative for Mac, Linux and Windows that records every source as its own file, and that AI agents can run.**

**Bevry fork:** this fork adds the Isocast Speaker Stage effects: **Face Video** (combined face detection/crop, Face Lookup with Face Avatar, circle crop/border and radial spectrum as a derived source), **Face Crop** and **Background Processing** (Background Removal or Background Blur, default blur strength `0.005`), an Audio Spectrum source, the shared Audio Subtitles & Dubbing speech pipeline, and optional Desert Ant Labs model backends through the installed `desertant` CLI. Read [DESIGN.md](DESIGN.md) for the fork architecture and decisions. Inherited upstream Isocast code is licensed under MIT or Apache 2.0. New work in this fork is licensed under the Reciprocal Public License 1.5.

**Fork additions so far:**

- **Native speech, no sidecar.** The Python `sidecar/`, `uv`/`.venv`, HTTP toggle panel (port 8787), `whisper-server` child processes and file-patching `dub` sources are removed. `isocast-speech` runs open-weight models in-process: whisper.cpp ASR through a small C shim, OPUS-MT translation (ONNX Runtime + Rust Unigram tokenizer), ArboTTS Nina/Omar synthesis (ONNX Runtime, MIT frontend rules, 48 kHz PCM), ECAPA-TDNN speaker embeddings with online cosine clustering (live shared-microphone caption/dub routing plus offline diarization), energy VAD and utterance/partial sequencing, plus a model registry with SHA-256 checks and cache paths. Offline operations are available in `isocast speech` and as `speech_transcribe`, `speech_translate`, `speech_speak` and `speech_diarize` engine/MCP methods.
- **Audio Subtitles & Dubbing source.** Add Source -> **Audio Subtitles & Dubbing** (`kind = "speech"`) selects an existing audio source and owns shared ASR, translation, **Original Language** (`Autodetect`, English or Indonesian) and diarization settings with **Subtitles Generation** and **Dub Generation** groups that can each be enabled or disabled. Subtitle outputs embed cues inside the recording container (MOV/MP4 tx3g timed-text tracks where supported) or save `.srt` sidecars alongside recordings (`embed_record_container`, `embed_file`); `embed_stream_container` is reserved for enhanced-RTMP timed-text, which remains an open item (legacy `embed_container` loads as both container flags). Dubbing uses ArboTTS into the native dub bus through the Audio Subtitles & Dubbing source, which is already its own Audio Mixer track; no extra separate recording or Enhanced RTMP dub track is added. Dub Generation shows a disabled **Retain Background Audio** option: separating vocals and mixing the dub over retained background audio at the right timestamp is a documented future stretch goal. Subtitles and dubbing share recognition, translation and diarization work per source utterance when languages overlap. Speech sources appear in the Audio Mixer and share one engine worker per underlying audio source. A `subtitles` source kind is a styled live caption textbox selecting a speech source and language; its scene item defaults to the full viewport width with a free aspect ratio (`fit = "stretch"`), text renders at each item's box dimensions, and legacy no-bounds items migrate to stretch boxes. Its properties put **Source**, **Speaker** and **Language** first, use one-line auto-fit within the box with **Max font size** as the upper limit (no minimum, no wrapping or line height), and legacy `size`/`line_height`/`wrap_width` fields still load. The old `subtitles`/`dubbing` audio filters were removed. Shared-microphone diarized slots publish `speaker.<source>.active` data keys that drive `color_correction` focus filters (`focus_speaker`/`focus_source`) to dim inactive speakers.
- **Subtitles & Dubbing dock and source actions.** A right-of-video **Subtitles & Dubbing** dock shows three selectable streaming panes — original-language captions, translated captions, and the dubbing transcript — with per-line times, green-to-red realtime delay indicators, an **Auto-scroll** toggle (enabled by default) at the top right of each pane, and a fixed current/average delay line under each pane header. The Statistics pane is removed; the dubbing pane shows synthesized dub lines with delay, target language, voice and engine. Fork model dropdowns (ASR, translator, TTS/voice, Face model, matte backend) show maker/licence/runtime/performance summaries on option hover and below the selected field. Right-clicking an Audio Mixer strip or an Advanced Audio Properties row can remove its source, cleaning scene placements, recording routes and dependent speech/subtitle/Face Video sources even for sources with no scenes.
- **Rune-only desktop app.** `isocast-rune` is the only desktop target; the Slint crates, vendor patch, profiles and scripts were deleted. Rune renders schema-built Effect/Audio Filters, subtitles source pickers, conditionally disabled Translator backend for target `none`, `follow_scene` in Advanced Audio Properties, speech model/pipeline status in Settings, and Audio Mixer controls for the Audio Subtitles & Dubbing source. Follow Scene works for Audio Subtitles & Dubbing rows (scoped by the scenes showing their underlying source), and Advanced Audio Properties has a Scenes column plus hover help on every column header. `scripts/bevry-app.sh` and `scripts/release.sh` build Rune with the fork bundle ids, support folder and signing identity.
- **Streamlined native effects:** **Face Video** (`kind = "floating_face"`) is one square combined derived source with shared bounds: **Face Detection** (optional **Face Lookup** using the Face Avatar picture as reference, **Face Crop** with whole-head centering across front and profile views, and **Fallback to Face Avatar if Face Missing** with a 3 s default avatar-fallback grace so brief detection misses never flash the avatar), **Face Avatar** (also the picture shown when detection is off), **Circle Crop** (the whole head fits the circle with balanced margins), optional **Circle Border**, and **Radial Audio Spectrum** (bars, colors, size, glow, opacity). It selects an existing non-derived video source, shares its frame slot without a second capture, and places as a fixed square item. Its properties preview draws the radial audio spectrum ring, and its audio-source picker lists only audio sources available to the current scene (including global Audio Mixer sources). The Rune video filter menu offers **Background Processing** (`background_processing`, legacy `background_removal`/`matte` aliases; **Background Removal** or **Background Blur** modes with MODNet default or legacy PP-HumanSeg), **Face Crop** (bundled YuNet, with Eyes/Neck/Shoulders/Bust/Hips/Knees/Toes zoom presets plus Custom fine-tuning) and upstream filters, plus the **Audio Spectrum** source (`audio_spectrum`, layers of bars/mirrored/horizontal/wave/circular). Legacy standalone Face Avatar Fallback, Circle & Spectrum, Floating Face filter and Spectrum kinds still load in old setups but are hidden from Add Filter.
- **Optional Desert Ant Labs models:** when the `desertant` CLI is installed (or `ISOCAST_DESERTANT_BIN` is set), **Face Lookup** can use `face_model = "desert_ant"` (Desert Ant Face 128-number faceprints for isolating different people across multiple Face Video sources) and speech sources can use `asr_engine = "desert_ant"` (Desert Ant Voz). Models are not bundled and run only through the vendor's CLI and cache; the default remains in-process YuNet and Whisper.
- **Examples and docs:** [examples/speaker-stage](examples/speaker-stage/README.md) uses speech sources, subtitle textbox sources, dubbing audio through the Audio Subtitles & Dubbing source, the streamlined visual filters and Audio Spectrum sources. Native model details and licences are in [DESIGN.md](DESIGN.md), [docs/options-and-hardware.md](docs/options-and-hardware.md) and [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).
- **Known open items:** Retain Background Audio (vocal removal plus timestamped background mixing behind dubbing, shown disabled in Dub Generation), Enhanced RTMP/FLV timed-text subtitle output (live caption keys and rendered subtitle sources remain the fallback), optional Apple Foundation Models/Siri adapters, and long-duration M1 measurements are marked in [.plans/1798143007000-isocast-fork-refinements.md](.plans/1798143007000-isocast-fork-refinements.md) and [.plans/1798157875182-isocast-subtitles-and-effects-bugs.md](.plans/1798157875182-isocast-subtitles-and-effects-bugs.md).

Isocast is a screen recorder and streaming app for macOS on Apple silicon
and for Linux (Ubuntu 24.04 and Debian 12), with an early preview for
Windows. It works like OBS, with
scenes, sources, transitions and an audio mixer, and it also saves each
screen, window and camera as a separate full-quality file (ISO
recording), all on one clock. On a Mac it uses
about half the CPU of OBS for the same recording, imports your OBS scene
collections, and answers the obs-websocket tools you already use. Written
in Rust, MIT or Apache 2.0.
[isocast.com](https://isocast.com)

![Isocast recording: the Screen scene shows terminal output with a picture-in-picture photo and a title, above the recording timer, frame rate, dropped frames and CPU; below are the scenes, the sources with their ISO badges, the audio mixer, the transitions and the Controls dock with Cover, Stop, Pause, Marker, Replay Buffer, Virtual Camera and Studio Mode](docs/images/app.png)

[Download](https://github.com/anomalyco/isocast/releases) ·
[Getting started](docs/getting-started.md) ·
[Isocast vs OBS](#isocast-vs-obs) · [FAQ](#faq)

## Why switch from OBS

- **Every source in its own file.** Fix a shot in your editor without
  re-recording: the program video plus one file per screen, window and
  camera, lined up by a session file. No plugin, no syncing by hand.
- **Lighter on your Mac.** In our benchmarks Isocast used 25–29% of a core
  where OBS used 58–71%, and 88–356 MiB of memory where OBS used
  619–1344 MiB ([how it was measured](docs/benchmarks.md)).
- **Edit in the app you already use.** Export a take to Final Cut Pro,
  Premiere Pro or Resolve: it opens with every angle on its own track,
  pointing at the files you recorded. Nothing is re-encoded or copied.
- **Bring your OBS setup.** On first launch Isocast finds your OBS scene
  collections and profiles and imports them; anything that can't come
  over is listed with the reason. Tools that speak obs-websocket (Touch
  Portal, community Stream Deck plugins, obs-websocket scripts) work
  unchanged.
- **Your AI agent can run it.** Connect OpenCode, Claude Code, Codex or
  Cursor with one command. An agent can see your scenes, build new ones,
  switch them, start a stream and check what's wrong. Every change is a
  version you can undo ([connect an agent](docs/agents.md)).
- **Scriptable.** The app, the `isocast` command and agents drive the same
  engine, so anything you can click you can automate.

## Isocast vs OBS

| | Isocast | OBS Studio |
|---|---|---|
| Price and licence | Free, MIT or Apache 2.0 | Free, GPL |
| Platforms | macOS 14+ on Apple silicon; Linux (Ubuntu 24.04, Debian 12); Windows x64 preview | macOS, Windows, Linux |
| Scenes, sources, transitions, Studio Mode | Yes | Yes |
| Each source as its own file (ISO), on one clock | Built in | Not built in (third-party Source Record plugin) |
| CPU for the same recording ([benchmarks](docs/benchmarks.md)) | About half of OBS's | Baseline |
| Memory, 1080p60 on a base M2 | 88 MiB | 630 MiB |
| Edit the ISO files after recording | Export a take to Final Cut Pro, Premiere Pro or Resolve, every angle on its own track | No, use another editor |
| Control | App, `isocast` CLI, MCP, and obs-websocket v5 (off by default) | App, obs-websocket and scripts |
| AI agents | Built in (MCP), with a picture and an undo for every change | Third-party tools over obs-websocket |
| Setup history: compare, restore and undo any change | Built in | Undo until you quit |
| Music kept out of the Twitch VOD | A switch on each source | Yes, by audio track |
| Stream Deck | Through obs-websocket (community plugins, Touch Portal); not Elgato's official OBS actions | Official Elgato plugin |
| Replay buffer | Yes | Yes |
| Virtual camera | Yes (macOS, Linux via v4l2loopback; omitted from unsigned Windows preview) | Yes, mature |
| Several stream destinations at once | Built in (RTMP/RTMPS) | Third-party plugin |
| Per-app audio | Yes (macOS 14.2+) | Yes |
| Plugins | Early ([process plugins, WebAssembly audio filters](docs/plugins.md)); no OBS plugins | Large ecosystem |
| Projectors and multiview | Yes | Yes |
| Extra canvases (9:16, square…), each with its own scenes and destinations | Built in | Third-party plugins (Aitum Vertical, Multistream) |
| Shape, gradient and video masks | Built in | Third-party plugin (Advanced Masks) |
| Adjusts quality live when the machine falls behind | Built in (never the recording) | No |
| Track record | New, in alpha | Years of polish |

OBS is the better choice today if you need a proven Windows app, a specific
OBS plugin, Elgato's official Stream Deck actions, or years of polish.
Isocast is for people who want separate files per source, a lighter app, or
a recorder that they or their agent can script.

![Isocast compared with OBS 32.2.2: less CPU, less memory, faster stop and launch, and no skipped frames on a base M2](docs/images/benchmark.png)

Isocast and OBS Studio 32.2.2 recording the same synthetic 1080p60 scene
(left: MacBook Pro, M4 Max) and 4K60 scene (right: base M2 Mac mini) with
hardware HEVC, median of 4 interleaved runs, October 2026. On the M2 4K
run, OBS reported 3,904 frames skipped; only 1,645 of 6,292 were distinct.
Synthetic sources, not real capture: see [docs/benchmarks.md](docs/benchmarks.md).

## Features

**On a Mac:**

- **Agents:** seven MCP tools cover the whole app. `overview` reads the setup
  and its problems, `apply` changes it and returns a picture of each scene it
  changed, and a mistake is refused with the valid values. A
  [scene design guide](docs/scene-design.md) keeps what it makes plain and
  readable.
- **Search:** ⌘K (Ctrl+K on Linux and Windows) finds any scene, source,
  transition, menu entry, output or setting, and opens or runs it.
- **Settings you can search:** type a setting, or OBS's name for it, and
  change it right in the results.
- **History:** every change is a version with who made it and when. Undo it,
  compare two versions, or restore one source, one scene or everything.
- **Stream starter:** `isocast template apply stream-starter` makes Starting
  soon, Live, Camera, Be right back and Ending scenes from your screen,
  camera and microphone, with a countdown, your handle and Twitch chat.
- **Cover:** one button, or a key you set, hides everything from viewers
  and mutes your microphones, and the same one puts it back.
- **Hide apps from a screen:** pick the apps viewers shouldn't see. You still
  see them; the stream and recordings don't.
- **Zoom to the mouse:** one press enlarges the screen around your pointer and
  follows it; the next puts it back. The screen's own file stays whole.
- **Cues and past shows:** scenes that switch by themselves at a time or when
  a countdown ends, and a log of every show with chapters to copy.
- **Leave out of Twitch VOD:** play music live and keep it out of the
  recording Twitch saves.
- **Read Twitch chat (early):** `isocast chat` and MCP can read a public
  Twitch channel without signing in ([guide](docs/chat.md)); sending and an
  in-app panel come later.
- Scenes and sources: screens, windows, cameras, microphones, desktop
  audio, one app's audio or everything but some apps (macOS 14.2+),
  pictures, videos (including WebM and MKV), text, countdowns, Twitch chat
  and web pages, with
  filters and an audio mixer.
- Transitions, including stingers with track mattes (WebM in VP8 or VP9,
  with transparency), and Studio Mode.
- ISO recording: any source as its own file, plus the program, with a
  `.session.json` that says where each file starts and where every scene
  switch and marker falls. Each ISO file can carry its own sound (the
  camera with the mic, the screen with desktop audio). Isocast warns
  before and during a take when this Mac can't keep up with every file,
  and suggests the closest setup that fits. Screen ISO files record in
  8-bit or, with HEVC, 10-bit for smoother gradients (Settings › Recording).
- Crash-safe takes: files are committed every half second, so a crash
  loses about 0.5 s, and they are repaired on the next launch. Pause and
  resume in the same file, and markers.
- **Export a take for Final Cut Pro, Premiere Pro or DaVinci Resolve:**
  `isocast project export-nle` writes a take as a project that opens with
  every angle on its own track, pointing at your original files (no
  re-encoding), with markers and each source's audio. The in-app editor
  is removed; existing `.isoprj` files stay untouched but no longer open
  in Isocast.
- **Remote control (early):** pair with another Mac running Isocast on
  your network (Settings › Remote Engines) and drive its engine from a window of
  its own. The desktop app currently shows remote monitors as polled stills
  (up to 5 fps, without sound).
- **Projectors and multiview:** the program, preview, any scene or any
  source full screen on another display or in a window, and an OBS-style
  multiview with tally (red program, green preview).
- **A canvas for every destination:** up to eight canvases besides the
  main one (a 9:16 vertical, a square, a story), each with its own size,
  frame rate, scene layouts, recording and stream destinations, so 16:9
  goes to Twitch while 9:16 goes to Shorts. Each has its own replay buffer,
  projectors and multiview tiles, and the single virtual camera can target any
  canvas.
- **Advanced masks:** shape masks (rounded rectangle, circle, polygon,
  star, heart) with soft edges, gradient masks, and source masks that use
  any source or scene, a video included, as a live mask. They stack and
  animate.
- Audio interfaces: pick a microphone source's inputs (one input records
  as centred mono at full level) and a Mono switch per source. Interfaces
  with more than two inputs record inputs 1 + 2 by default.
- **Replay buffer:** keep the last 5–300 seconds of the program in memory
  and save them with a click or a hotkey.
- **Virtual camera:** the program as a camera for Zoom, Meet, FaceTime
  and other apps, updated with the app, and **Remove Virtual Camera**
  when you're done with it.
- Flip Horizontal and Flip Vertical for any source (the ISO file keeps
  the picture as captured).
- Streaming to Twitch, YouTube, Kick, Facebook or any RTMP/RTMPS server,
  or to several at once, each with its own key kept in your Keychain.
  Starting a stream during a recording no longer drops ISO frames.
- First launch finds your OBS scene collections and offers to import them,
  then **Optimize** picks settings this Mac can keep up with, for
  recording, streaming or both, from a measured profile of this Mac.
- **Automatic quality:** while you record or stream, a governor steps down
  streams, previews and extra canvases when the Mac falls behind and back
  up when it recovers, never your program or ISO files. Settings you pin
  stay put.
- obs-websocket v5 compatibility (`isocast websocket enable`), so OBS
  remotes, Touch Portal, community Stream Deck plugins and obs-websocket
  scripts (obs-cmd, obsws-python) can drive Isocast.
- Profiles and scene collections, as in OBS, global hotkeys, the
  `isocast` CLI and MCP tools for agents, with every engine method
  described as OpenRPC (`isocast api spec --json`).
- A warning when another app or a busy or hot Mac threatens the
  recording, before frames drop.
- Automatic updates. macOS prompts name the engine "Isocast Engine".

**On Linux:**

- Screens and single windows, chosen in your desktop's screen-sharing
  dialog (or with `isocast screen pick`), cameras (including NV12-only
  ones), microphones, desktop audio, media files and web pages, recorded to the program and ISO files.
- NVENC on NVIDIA GPUs: 1080p60 recording without dropped frames on a
  tested Tesla T4.
- Previews through shared memory when the app and engine run on the same
  computer.
- The virtual camera through a v4l2loopback device you set up; Isocast
  never loads the module or asks for root.
- OBS import from `~/.config/obs-studio`, a dark title bar, the app's own
  menu bar and icon, Linux key names and your desktop's file chooser for
  Open and Export.
- `isocast doctor` checks capture, the codec, camera access and real-time
  audio scheduling.
- Updates are manual (see [Download](#download)). On Hyprland, a closed
  window's ISO keeps its last picture until the take stops; window capture
  on GNOME and KDE isn't tested yet.

**On Windows (x64 preview):** scenes and sources, the program and each source
in its own file with NVENC or Media Foundation, and streaming at a different
size from the recording. The installer isn't code-signed yet, so it omits the
virtual camera DLLs.

**Coming next** (not in a release yet; see [coming soon](docs/coming.md)):

- **More remote control:** live video and sound for remote monitors (today
  remote windows in the app show stills at up to 5 fps, without sound), and a
  choice of where sound plays.
- **Windows:** a code-signed installer (required before shipping the virtual
  camera DLLs, omitted from the unsigned preview), and a Media Foundation
  virtual camera that works in every app.
- Later ideas: running real OBS plugins in a
  helper process, Elgato Stream Deck's own protocol and WebAssembly sources.

## A closer look

**Every source in its own file.** One take: the program video, an ISO file
per source and the session file that lines them up.

![One take in Finder: the program video, an ISO file per source and the session file that lines them up](docs/images/recordings.png)

**Studio Mode.** Line up the next scene in the preview while the program
stays on air, then take it live with a cut, a fade or a stinger.

![Studio Mode while recording: Intro is in preview on the left and Main is live on the right. The Transition button, Cut, Fade and Fade to Black sit between them.](docs/images/studio.png)

**Multiview.** The preview, the program and every scene in one window,
with a red tally on what's on air and green on what's next.

![The Multiview window: the Intro scene in preview with a green border and the live Screen scene in the program with a red border across the top, and below them tiles for the Screen, Intro and Be Right Back scenes, Screen outlined in red and Intro in green](docs/images/multiview.png)

**A vertical canvas beside the main one.** The same sources laid out for
9:16, recorded and streamed alongside the main canvas.

![The main window with the Screen scene in its 16:9 monitor and, to its right, the Vertical monitor showing the same scene arranged at 1080×1920: the terminal on top, the landscape photo below it and the lower-third title over the photo](docs/images/vertical.png)

**More canvases, one per platform.** Beyond the vertical one, add canvases
for Shorts, a square feed or anything else, each with its own size, frame
rate, scenes and stream destinations. The canvas monitor's menu switches
between them, and Settings › Video › Extra Canvases sets them up.

![The main window with the Screen scene in its 16:9 monitor and, at the right, the canvas monitor labelled YouTube Shorts with its menu open: the YouTube Shorts and Feed canvases, Show Canvas Monitor, Large Canvas Monitor, Edit Main Canvas, Edit YouTube Shorts Canvas, Use Main Layout for This Scene, Record YouTube Shorts Canvas, Set Up YouTube Shorts Stream, Projectors and Multiview, and Canvas Settings](docs/images/canvases-menu.png)

![Settings, Video page: the main canvas at 1080p and 60 fps, then Extra Canvases with the YouTube Shorts canvas opened at 1080×1920 and 60 fps, Follow main scenes on and Record this canvas off, a Feed canvas at 1080×1080 and 30 fps below it, and Add a canvas with four shapes to choose](docs/images/canvases-settings.png)

**Masks.** Show a source inside a shape (a circle, star, heart, polygon or
rounded rectangle) that you can move, size and turn, or let another
source's live picture, such as a video, decide what shows.

![Properties for the Host picture, Filters tab, with a circle shape mask: the picture cut to a circle at the top, and below it the filter list and the Shape, X, Y, Width, Height, Rotation, Combine, Feather and Invert fields](docs/images/masks-shape.png)

![Properties for the Reveal picture, Filters tab, with a source mask: its Mask source is a looping video called swirl, the channel is Luminance, and Combine and Fit are set below](docs/images/masks-source.png)

**Choose what gets its own file** in Settings › Recording.

![Settings, Recording page, ISO Recording: Record separate ISO files is on, with the encoder, format, color depth and quality for those files, and the Terminal and Slides sources are ticked to get their own files with the mic; a search field and the list of pages are at the left](docs/images/settings.png)

**Stream to several places at once.** Settings › Stream lists each
destination with its own key, on or off.

![Settings, Stream page, Destinations: Twitch, YouTube and a custom backup server, each with a checkbox to turn it on or off, Twitch opened to its service, server and stream key, and a row of services to add another](docs/images/stream.png)

**Bring your OBS scenes:** on first launch Isocast offers the
scene collections it finds, then **Optimize** picks settings this Mac can
keep up with.

![Import from OBS, Choose scene collections: three OBS scene collections, each with its scenes, sources and its profile's size, frame rate, codec, format and stream settings, the first one ticked, ready to import](docs/images/obs-import.png)

![The Auto-Configuration Wizard after Optimize: 1080p60, HEVC Medium, 2 ISO files, with room to spare, then each change from the current setup, and Apply Settings](docs/images/optimize.png)

**Tuned to your Mac.** Isocast measures this Mac once, quietly, and
Optimize uses that machine profile to choose settings it can keep up with.
While you record or stream, **Automatic Quality** lowers only what you
allow (the preview's refresh, the vertical canvas's frame rate, a stream's
bitrate) when this Mac falls behind, says why in Settings, and puts it all
back once the load passes.

![Settings, Advanced page, Automatic Quality: Adjust automatically under load is on, with checkboxes to keep the preview refresh rate, extra canvas frame rates and stream bitrate and to allow ISO frame thinning, and the current state below: At requested quality](docs/images/governor.png)

**Script it.** The `isocast` command drives the same engine as the app.

![The isocast command in a terminal: putting a scene on air, starting a recording, adding a marker, switching scenes, stopping with three files and nothing dropped, then printing the show's chapters](docs/images/cli.png)

## Download

### Mac

1. Get the latest **Isocast.dmg** from
   [Releases](https://github.com/anomalyco/isocast/releases).
2. Open it and drag Isocast to Applications.
3. Isocast updates itself: it checks daily and asks before installing, or
   use **Isocast › Check for Updates…**.

You need a Mac with Apple silicon (M1 or later) and macOS 14 Sonoma or
later. Intel Macs aren't supported.

### Linux

From [Releases](https://github.com/anomalyco/isocast/releases), download
`SHA256SUMS` and **one** `.deb` into a new, empty folder. Match your
distro and the architecture printed by `dpkg --print-architecture`
(`amd64` or `arm64`), then run the commands below in that folder. The
checksum verifies the download; the packages aren't signed.

**Ubuntu 24.04:**

```sh
sha256sum --ignore-missing -c SHA256SUMS && sudo apt install ./isocast-*-ubuntu24.04-$(dpkg --print-architecture).deb
```

**Debian 12 (bookworm):** install the `.deb` on stock bookworm for synthetic
recording. If [Settings → Diagnostics reports that PipeWire is unavailable](docs/images/pipewire-unavailable.png),
only PipeWire capture and playback are affected. For capture, use 1.0.5 or
later from bookworm-backports:

```sh
echo 'deb https://deb.debian.org/debian bookworm-backports main' | sudo tee /etc/apt/sources.list.d/bookworm-backports.list
sudo apt update
sudo apt install -t bookworm-backports libpipewire-0.3-0 pipewire wireplumber
sha256sum --ignore-missing -c SHA256SUMS && sudo apt install ./isocast-*-debian12-$(dpkg --print-architecture).deb
```

**Browser sources:** both `.deb` packages include the browser helper. The tarball needs WebKitGTK 6
and GTK 4's `gtk4-broadwayd`. On Ubuntu, use the `.deb` to install the
AppArmor profile for WebKit's sandbox. Run `isocast doctor` to check it.

**Other glibc distributions (including Arch), or a per-user install:**
choose `isocast-linux-<arch>.tar.gz` for `uname -m` (`x86_64` or `aarch64`).
The portable build targets Debian 12's glibc 2.36 or newer. Install the
runtime libraries listed in the archive's `README.txt`, then run its
`./install.sh`; don't install it over a `.deb`.

**First launch:** Isocast uses your distro’s OpenH264 for software H.264
encoding and live previews if you haven’t installed Cisco’s binary. The wizard
and `isocast doctor` show which library is in use. If neither is available,
choose **Download** to get Cisco’s verified 2.6.0 binary as your user, or
run `isocast-openh264-install` later (`--remove` removes only that copy).
Cisco’s patent licence covers its own downloaded binary, not distro builds.
OpenH264 Video Codec provided by Cisco Systems, Inc.

**Packagers:** you can depend on a working OpenH264 2.x ≥ 2.6 with soname
`libopenh264.so.8`. Lookup is at run time: an explicit absolute
`$ISOCAST_OPENH264` path, then the verified Cisco download in
`~/.local/lib/isocast`, then the soname through the system loader.

When you add a
screen or window, your desktop asks which one to share (a source waiting
for a choice shows in **Choose screens and windows**, or run `isocast
screen pick`); if no picker opens,
install `xdg-desktop-portal` and your desktop's backend
(`xdg-desktop-portal-gnome` or `xdg-desktop-portal-kde`). `isocast doctor`
reports capture and codec problems.

**Updating:** finish any recording or stream, quit Isocast, run
`isocast engine shutdown`, then download the newer `.deb` and
`SHA256SUMS` into an empty folder and repeat the commands above. Settings
and recordings stay in place.

### Windows (preview)

1. Get `Isocast-…-windows-x64-setup.exe` from
   [Releases](https://github.com/anomalyco/isocast/releases).
2. Run it. The installer isn't signed yet, so SmartScreen shows a warning:
   choose **More info**, then **Run anyway**.

You need 64-bit Windows 11 or 10.

Isocast is in alpha: expect rough edges, and keep a backup recorder for
anything you can't redo.

### Run an engine on a server

Use the portable Linux tarball for the server's `uname -m`. On Debian 12,
install `libssl3 libgcc-s1 libvulkan1 mesa-vulkan-drivers curl bzip2 ca-certificates`
(use your GPU's Vulkan driver instead of Mesa's software driver if available).
From the unpacked tarball, run as the user who will own the recordings:

```sh
./install.sh --engine-only
export PATH="$HOME/.local/bin:$PATH"
isocast doctor
isocast remote enable
isocast remote pair --show
```

The CLI starts the daemon. Nothing opens a desktop window, and installation
alone does not enable network access. On the controlling computer, use the
same Isocast build, run `isocast remote pair SERVER --code-stdin`, and enter
the displayed six-digit code within two minutes. Check `isocast --engine SERVER status`.
Allow TCP 47470 only from intended clients on your LAN or VPN. See
[Remote engines](docs/remote-engines.md) for permissions, keys and revocation.

The install downloads verified Cisco OpenH264 for software H.264 recording
and streaming (`--engine-only --no-openh264` skips it). GStreamer adds file
decoding; PipeWire adds desktop capture and playback; GTK 4 and WebKitGTK 6
add browser sources when WebKit's sandbox is available. None is needed for
synthetic takes or RTMP.

## First steps

1. **Open Isocast and allow access.** On a Mac, the permissions step asks for
   screen recording, camera and microphone access; macOS may ask you to
   reopen Isocast after granting screen recording. On Linux, your desktop
   asks which screen or window to share when you add one.
2. **Pick a start.** *Start with this Mac* (*this computer* on Linux) builds ready-made scenes from
   your screen, camera and microphone. *Import from OBS* brings an OBS
   scene collection over.
3. **Record.** Press **Start Recording**, then **Stop**. **File › Show
   Recordings** opens the folder.

More in [Getting started](docs/getting-started.md).

## FAQ

**Can I import my OBS scenes?**
Yes. *Import from OBS* (or `isocast setup import-obs`) reads OBS scene
collections and profiles from `~/Library/Application Support/obs-studio`
on a Mac, `~/.config/obs-studio` on Linux, or an exported `.json`, and lists anything without an Isocast equivalent.
The [OBS parity table](docs/obs-parity.md) shows how each OBS source,
filter and transition maps.

**Does it work with my Stream Deck?**
Through obs-websocket. Run `isocast websocket enable`; it prints the
address (`ws://127.0.0.1:4455`) and a password once. Enter both in the
tool's OBS WebSocket settings: Touch Portal, Streamer.bot, Bitfocus
Companion, community Stream Deck plugins that use obs-websocket, or
scripts like obs-cmd. Elgato's official Stream Deck OBS actions use their
own OBS plugin rather than obs-websocket, so they don't connect.

**Does it support stingers and WebM?**
Yes: stinger transitions with track mattes, and WebM (VP8 or VP9, with
transparency) and MKV files in media sources and stingers, so older OBS
stingers in VP8 work too. Stingers play their sound.

**Can I edit in Isocast?**
No, Isocast is a recorder. Export a take to your editor instead:
`isocast project export-nle` writes a Final Cut Pro, Premiere Pro,
Resolve or OpenTimelineIO project with every ISO source on its own track,
pointing at the files you recorded. Nothing is re-encoded or copied.

**Can an AI agent set up or run my stream?**
Yes. [Connect it](docs/agents.md), then ask for what you want: "make me a be
right back scene", "why is my mic quiet?". The agent can also start and stop
recordings and streams, so give it the same care as any tool that can act for
you. Everything it changes in your setup is in **Edit › History**, with Undo.

**Can it stream to Twitch or YouTube?**
Yes: Twitch, YouTube, Kick, Facebook or any RTMP/RTMPS server, or
several at once, while recording if you like. See [Streaming](docs/streaming.md).

**Where do my recordings go?**
To `~/Movies/Isocast` on a Mac and `~/Videos/Isocast` on Linux, unless
you choose another folder in Settings › Recording, one folder per recording. Each take holds the program video, one
file per ISO source (`SCREEN-…`, `CAMERA-…`) and a `.session.json`.
Files are committed every half second, so a crash loses about the last
0.5 s, and Isocast repairs the files on its next launch (a power cut can
lose more; nothing is guaranteed then). [More on crash-safe
takes](docs/crash-safe-takes.md).

**Is it free? Is it open source?**
Yes and yes: free, MIT or Apache 2.0. It's a new app written in Rust, not
a fork of OBS, and no OBS code was read or copied.

**Does it work on Windows or Linux?**
Linux, yes: Ubuntu 24.04 and Debian 12. Windows has an early x64 preview
(see [Download](#download)).

## Docs

- [Getting started](docs/getting-started.md),
  [recording](docs/recording.md), [streaming](docs/streaming.md)
- [Hotkeys](docs/hotkeys.md), [cues](docs/cues.md),
  [scenes as code](docs/scenes.md), [plugins](docs/plugins.md)
- [Let an AI agent run Isocast](docs/agents.md), and its
  [scene design guide](docs/scene-design.md)
- References: [CLI](docs/cli.md), [setup files](docs/setup-reference.md),
  [MCP tools for agents](docs/mcp-tools.md)
- [Benchmarks against OBS](docs/benchmarks.md),
  [OBS parity](docs/obs-parity.md), [coming soon](docs/coming.md)

---

Building from source, how it works inside, and how to contribute:
[CONTRIBUTING.md](.github/CONTRIBUTING.md). Licensed under
[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE); third-party licences
are in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

## Fork license

The upstream Isocast code is licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE). New work in this fork, including the Speaker Stage effects, fork documentation, samples, and test tooling, is licensed under the [Reciprocal Public License 1.5](LICENSE.md).
