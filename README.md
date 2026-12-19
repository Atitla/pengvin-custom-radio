# Custom Radio for PengVIn

Custom Radio 0.2.2-preview.1 adds a 23rd station for music on your PC. The 22 original stations keep their positions. **Off** silences that receiver even if it remembers Custom Radio. This Linux x86-64 preview targets GTA VI 1.0.2.1 and PengVIn mod ABI 1.4.

## Install

1. Close the game. Find your mods folder in **PengVIn Launcher → Mods**.
2. Extract the ZIP directly there. You should see `custom-radio/mod.toml`, `custom-radio/libcustom_radio.so` and an empty **Custom Radio Music** folder beside `custom-radio`.
3. Put your music in **Custom Radio Music**. Album subfolders work. To use an existing library instead, create `custom-radio/music-folder.txt` with its full Linux path on one line, for example `/home/you/Music`. Use the actual path without quotes or `~`. Restart after changing this file.
4. Enable **Custom Radio** in the launcher and start the game normally. Turn on a vehicle radio, headphones, phone radio or an interactive stereo and select **Custom Radio** at the end of the station list.

Use only one mod that adds a radio station at a time. PengVIn’s Spotify Radio example needs the same slot. If the stock list is incompatible, Custom Radio leaves it alone.

## Controls and artwork

- Pausing the game also pauses the current track, including on the map and in settings. Unpause to pick up where you left off.
- All receivers share one queue. Switch to **Off** or another station to stop that receiver. Return to Custom Radio to resume.
- On foot, headphones and phone radio use the game’s personal radio. When it isn’t playing Custom Radio, you can hear the nearest powered stereo or portable speaker tuned to Custom Radio. Volume fades with distance and reaches silence at 40 metres. Entering a vehicle with its own radio switches to the vehicle receiver.
- World playback covers interactive radio objects that the game registers. Fixed ambient sound sources and directional audio are unsupported.
- While Custom Radio is playing, open the radio wheel to see a progress bar below the station selector. The time on the right shows elapsed time and total duration. If the file has no duration, the total reads `--:--`.
- Press **Ctrl + Left** for the previous song or **Ctrl + Right** for the next.
- On Xbox, hold **D-pad Left** first, then tap **X** for previous or **B** for next. You can keep Left held for repeated taps. These shortcuts are on by default and separate from the two controller bindings, which start unbound.
- Under **Pause → Settings → PengVIn → Mods**, turn off **D-pad Left shortcuts** to use custom bindings only. A notification shows each changed binding immediately. PengVIn remembers saved bindings across updates. Reset each song action to restore its defaults.
- You can also adjust volume or turn off **Play local music** there. To remove the station, disable the package in the launcher before starting the game.
- The wheel shows the first track’s cover before playback, then the current track’s cover. It prefers a front cover and crops a supported embedded JPEG or PNG to a square. A **MOD** logo appears while loading or when no usable artwork is available. The mod reads artwork locally and keeps thumbnails in memory.

## Music

- Tracks play in path order and loop. A notification shows the filename without its extension.
- The scanner checks once per second. New or replaced files need two matching scans. It skips hidden entries and nested symlinks. Removing the current file advances playback. The mod never edits or deletes songs.
- Supports common mono and stereo MP3, FLAC, PCM WAV, Ogg Vorbis, AAC and AAC in M4A. Unsupported codecs or broken tracks are skipped. Check `.pengvin/logs/custom-radio.log` under the mods folder for the music path, track count and errors.
- Playback uses a separate PengVIn audio stream. This build has no game-world acoustics or streaming services. It needs no separate VISE install or external audio player.

To update, extract the new ZIP over the same files. To uninstall, close the game and remove only the **custom-radio** package directory. Keep **Custom Radio Music** and any existing library.

Output is converted to 48 kHz stereo for PengVIn’s shared audio stream. The log shows radio state changes, the stream format and the first accepted write.

## Build from source

Use Linux x86-64, Rust with Cargo (tested with 1.99.1), and Python 3. Place a PengVIn source checkout beside this repository, with its SDK at `../PengVIn/crates/pengvin-mod`. The tested revision is `bd66bedcb0c35edd55cee7e90a3a0a9e207dce47` from Radicle repository `rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b`. The smoke test also uses PengVIn’s station example and FFmpeg to simulate the wheel and generate test tracks.

Run these commands from the mod repository.

```sh
cargo test --locked
python3 tests/smoke.py
python3 package.py
```

The installer archive is written to `../custom-radio-linux-x86_64.zip`. Use that ZIP for installation. GitHub’s source archive contains the source code only.

## Credits

The original [GTA6 Custom Radio project](https://github.com/kunaiss/GTA-6-Custom-Radio-Station) inspired this port. The Rust mod is licensed under GPL-3.0-or-later. Station registration, label handling and wheel measurement adapt PengVIn’s GPL-3.0-or-later Spotify Radio example at bd66bedcb0c35edd55cee7e90a3a0a9e207dce47. The mod uses PengVIn’s Rust SDK, Symphonia, Rubato and image. The ZIP includes dependency notices and the GPL text in licenses/pengvin-mod/. It contains no game files or music.
