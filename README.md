# MusicCast Controller

Control your Yamaha MusicCast rooms from your computer, and play the computer's sound in any of them.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/app-light.png">
  <img src="docs/app.png" alt="The app: a list of rooms with volume sliders, and the chosen room's music and controls">
</picture>

## What it does

- **Controls every room:** power, volume, source, favourites, sound settings, linked rooms, sleep timer and saved routines.
- **Plays your computer's sound** in one room or several, over AirPlay or as a network stream. Other AirPlay speakers work too.
- **Takes over the volume keys** while a room plays your computer, with a small volume display. The keyboard's mute light can follow the rooms. (Windows)
- **Reconnects by itself** when the network drops.

<img src="docs/volume.png" width="380" alt="The volume display, showing two rooms">

## Download

Get the file for your system from the [latest release](../../releases/latest).

| System | File | First start |
| --- | --- | --- |
| Windows 10 and 11 | `.exe` | SmartScreen may warn: choose **More info**, then **Run anyway** |
| macOS 14.6 or later | `.dmg` | macOS will block it: open **System Settings > Privacy & Security** and choose **Open Anyway** |
| Linux | `.AppImage`, `.deb` or `.rpm` | needs PulseAudio or PipeWire |

The warnings appear because the app is not signed with a paid certificate.
It is developed and used on Windows. The macOS and Linux versions are built and pass the automatic tests, but nobody has tried them with real receivers yet.

## Playing the computer's sound

| Mode | How it works | Delay | Use for |
| --- | --- | --- | --- |
| **Low delay** | AirPlay: the computer pushes sound to the receiver | about 0.4 s, adjustable from 0.3 s | everyday listening |
| **Steady** | The receiver fetches a live stream from the computer | 1.5 s or more | music |

Low delay keeps several receivers on one shared clock. In Steady mode, rooms on different receivers may be slightly apart.

**Watching YouTube?** The sound trails the picture, so the release also has a small extension for Chrome and Edge that holds the picture back to match. Unzip `youtube-picture-delay.zip`, open `chrome://extensions` (or `edge://extensions`), turn on Developer mode, choose **Load unpacked** and pick the folder.

Password-protected AirPlay speakers, and speakers that only accept Apple devices, are not supported.

## For developers

Rust, [Tauri 2](https://tauri.app) and Svelte 5. `crates/core` does discovery, control and streaming; `src-tauri` is the desktop app; `ui` is the interface.

```
npm ci                              # once
npm run tauri dev                   # run while developing
npm run tauri build                 # make an installer for this system
npm run dev                         # the interface alone, with sample rooms
npm run check                       # type-check the interface
cargo test --workspace              # tests
cargo run --bin mcc-cli -- devices  # list receivers without the app
```

Pushing a tag such as `v0.4.0` builds all three systems and publishes a release.

---

Not affiliated with Yamaha. MusicCast is a trademark of Yamaha Corporation.
