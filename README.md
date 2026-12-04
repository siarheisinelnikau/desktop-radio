# Desktop Radio

[Download the latest Windows release](https://github.com/siarheisinelnikau/desktop-radio/releases/latest)

Desktop Radio is a portable internet radio for Windows 10 and 11 (x64). Run `DesktopRadio-v0.3.6.exe` to open the player. Playback continues when you close the panel. Click the notification-area icon to reopen it, or right-click for playback controls, Settings, and Quit.

The executable contains the Rust runtime, audio decoders, station catalog, and application icon. It uses the APIs provided by Windows and runs without an installer, additional runtimes, or companion files.

For the Voyah Free center display, see [Voyah Radio for Android](https://github.com/siarheisinelnikau/voyah-radio).

![Desktop Radio player in the Dark theme](docs/screenshots/player.png)

![Compact player with the station list collapsed](docs/screenshots/compact.png)

## Features

- Browse 268 stations from Belarus, Russia, Kazakhstan, and around the world. Search by name or frequency, save favorites, and control station order and visibility.
- Use the station list button in the player toolbar to switch between the full and compact views. The player remembers your choice.
- Drag the header to move the player, or drag its bottom-right corner to resize it proportionally. The station list expands to the left from the player's right edge when space allows. The full and compact views remember their sizes independently.
- Open station search with the magnifying glass or Ctrl+F. Closing search makes room for a seventh station row.
- Play MP3, AAC, FLAC, and Ogg Vorbis radio streams. The player handles common HLS playlists and shows track metadata when a station publishes it.
- Switch stations in the tray or with Windows media controls. Optionally resume the last station when the application starts.
- Start Desktop Radio in the notification area when you sign in to Windows. This is enabled by default and can be disabled in Settings.
- Choose separately whether the opening animation plays on launches that show the player and when you open it from the notification area.
- Click the opening animation or press Escape to go straight to the player. The animation respects the Windows motion setting.
- Shape the sound with a ten-band equalizer from 31 Hz to 16 kHz. Choose a live spectrum or waveform and a Dark, Light, or Amber theme. Dark is the default.
- Use the interface in English, Russian, or Kazakh. Press Escape to close search or dismiss the player.
- Check for updates from Settings. The optional startup check runs in the background. An accepted update is verified against its published SHA-256 checksum before the executable is replaced.

| Equalizer | Settings |
| --- | --- |
| ![Ten-band equalizer](docs/screenshots/equalizer.png) | ![Appearance, Windows startup, and update settings](docs/screenshots/settings.png) |

| Light player | Light settings |
| --- | --- |
| ![Player in the Light theme](docs/screenshots/light-player.png) | ![Appearance settings in the Light theme](docs/screenshots/light-settings.png) |

| Amber theme | Station management |
| --- | --- |
| ![Amber theme with the waveform visualization](docs/screenshots/amber.png) | ![Station ordering and visibility controls](docs/screenshots/stations.png) |

![Broadcast mast, signal rings, and tuning needle in the opening animation](docs/screenshots/intro.png)

## Build

Use Rust 1.96 or later with the Windows MSVC toolchain and Windows SDK.

```powershell
cargo build --release --locked --target x86_64-pc-windows-msvc
Copy-Item target/x86_64-pc-windows-msvc/release/DesktopRadio.exe DesktopRadio-v0.3.6.exe
```

The application saves preferences in `%LOCALAPPDATA%\DesktopRadio\settings.json`. Updating the executable preserves that file.

## License

[GNU General Public License v3.0](LICENSE). The station data comes from the upstream GPLv3 catalog. [Station catalog source](https://github.com/siarheisinelnikau/voyah-radio/blob/main/app/src/main/assets/stations.json)

The opening animation is a Rust port of the GPLv3 Android implementation. [Animation source](https://github.com/siarheisinelnikau/voyah-radio/blob/main/app/src/main/java/app/voyahradio/ui/RadioIntro.java)
