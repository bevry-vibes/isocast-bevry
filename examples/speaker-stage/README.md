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

The sample setup is a test composition, not a performance recommendation. The debug engine is slower than a release build.
