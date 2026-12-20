# Custom Radio for PengVIn

Custom Radio 0.2.3 adds a 23rd radio station for music on your PC. This Linux x86-64 preview targets GTA VI 1.0.2.1 and PengVIn mod ABI 1.4.

## Install

1. Close the game. Find your mods folder in **PengVIn Launcher → Mods**.
2. Extract the ZIP directly there. You should see `custom-radio/mod.toml`, `custom-radio/libcustom_radio.so` and an empty **Custom Radio Music** folder beside `custom-radio`.
3. Put your music in **Custom Radio Music**. Album subfolders work. To use an existing library instead, create `custom-radio/music-folder.txt` with its full Linux path on one line, for example `/home/you/Music`. Use the actual path without quotes or `~`. Restart after changing this file.
4. Enable **Custom Radio** in the launcher and start the game normally. Turn on a vehicle radio, headphones, or an in world radio and select **Custom Radio** at the end of the station list.

Use only one mod that adds a radio station at a time. PengVIn’s Spotify Radio example needs the same slot. If the stock list is incompatible, Custom Radio leaves it alone.

## Controls and artwork

- Pausing the game also pauses the current track, including on the map and in settings. Unpause to pick up where you left off.
- Press **Ctrl + Left** for the previous song or **Ctrl + Right** for the next.
- On Xbox, hold **D-pad Left** first, then tap **X** for previous or **B** for next. You can keep Left held for repeated taps. These shortcuts are on by default and separate from the two controller bindings, which start unbound.
- Hold **D-pad Left** first, then squeeze **RT** to fast-forward or **LT** to rewind. A light pull starts at **2×** and a full pull reaches **10×**. Playback drops to 15% of your current volume while scanning. Release the trigger or Left to restore normal speed and volume. Rewind stops at the start of the song. Pulling both triggers together returns to normal speed.
- Under **Pause → Settings → PengVIn → Mods**, turn off **D-pad Left shortcuts** to use custom bindings only. A notification shows each changed binding immediately. PengVIn remembers saved bindings across updates. Reset each song action to restore its defaults.
- Turn off **Gameplay notifications** (on by default) to hide song and empty-folder notices. Settings confirmations, including key binding changes, still appear.
- You can also adjust volume or turn off **Play local music** there. To remove the station, disable the package in the launcher before starting the game.
- The wheel shows the first track’s cover before playback, then the current track’s cover. It prefers a front cover and crops a supported embedded JPEG or PNG to a square. The previous cover stays visible while the next one loads. The **MOD** logo appears on first load or when a track has no usable artwork. The mod reads artwork locally and keeps thumbnails in memory.
- When Custom Radio is centered on the wheel, the current song appears below the playback bar. The title comes from the filename without its extension.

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

The original [GTA6 Custom Radio project](https://github.com/kunaiss/GTA-6-Custom-Radio-Station) inspired this port. The Rust mod is licensed under GPL-3.0-or-later. The mod uses PengVIn’s Rust SDK, Symphonia, Rubato and image. The ZIP includes dependency notices and the GPL text in licenses/pengvin-mod/. It contains no game files or music.
