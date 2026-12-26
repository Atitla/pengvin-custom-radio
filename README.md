<img width="1280" height="720" alt="image" src="https://github.com/user-attachments/assets/a7d95ae9-455e-4ecf-a255-40e50ac1733f" />

## Custom Radio for PengVIn

Custom Radio 0.2.6 adds a radio station for music on your PC. This Linux x86-64 preview targets GTA VI 1.0.2.1 and PengVIn mod ABIs 1.4 through 1.9 (PengVIn 0.3.0 through 0.3.3). It needs no separate VISE install or external audio player.

## Install

1. Close the game. Find your mods folder in **PengVIn Launcher → Mods**.
2. Extract the ZIP directly there. You should see `custom-radio/mod.toml`, `custom-radio/libcustom_radio.so` and an empty **Custom Radio Music** folder beside `custom-radio`.
3. Put your music in **Custom Radio Music**. Album subfolders work. To use an existing library instead, create `custom-radio/music-folder.txt` with its full Linux path on one line, for example `/home/you/Music`. Use the actual path without quotes or `~`. Restart after changing this file.
4. Enable **Custom Radio** in the launcher and start the game normally. Turn on a vehicle radio, headphones, or an in-world radio and select **Custom Radio** at the end of the station list.

Use only one mod that adds a radio station at a time. PengVIn’s Spotify Radio example needs the same slot. If the stock list is incompatible, Custom Radio leaves it alone.

## Controls

On Xbox, open the radio selector and center **Custom Radio**. Hold **D-pad Left** first, then use the following buttons.

| Button | Action |
| --- | --- |
| **D-pad Up** or **D-pad Down** | Raise or lower **Music volume** in 5% steps. Hold to repeat. |
| **Menu** (three lines) | Toggle **Shuffle** without restarting the current song. |

The row below the song title shows the shortcuts, volume percentage and **Shuffle ON** or **Shuffle OFF**. Both settings are saved by PengVIn and can also be changed under **Pause → Settings → PengVIn → Mods**. Music volume affects only Custom Radio.

### Other controls

- Press **Ctrl + Left** for the previous song or **Ctrl + Right** for the next.
- On Xbox, hold **D-pad Left** first, then tap **X** for previous or **B** for next. You can keep Left held for repeated taps. These shortcuts are on by default and separate from the two controller bindings, which start unbound.
- Hold **D-pad Left** first, then squeeze **RT** to fast-forward or **LT** to rewind.
- Under **Pause → Settings → PengVIn → Mods**, turn off **D-pad Left shortcuts** to hide the shortcut row and use custom bindings only. PengVIn remembers saved bindings across updates.
- Turn off **Gameplay notifications** (on by default) to hide song and empty-folder notices.
- You can also turn off **Play local music** there. To remove the station, disable the package in the launcher before starting the game.

## Music

- Tracks loop in path order by default. Shuffle plays the library in random rounds. Previous retraces your recent songs. Turning shuffle off resumes path order from the current song.
- The scanner checks once per second. New or replaced files need two matching scans. It skips hidden entries and nested symlinks. The mod never edits or deletes songs.
- Supports common mono and stereo MP3, FLAC, PCM WAV, Ogg Vorbis, AAC and AAC in M4A. Unsupported codecs or broken tracks are skipped. Check `.pengvin/logs/custom-radio.log` under the mods folder for the music path, track count and errors.
- Playback uses a separate PengVIn audio stream. This build has no game-world acoustics or streaming services.

To update, extract the new ZIP over the same files. To uninstall, close the game and remove only the **custom-radio** package directory.

## Build from source

Use Linux x86-64, Rust with Cargo (tested with 1.99.1), and Python 3. Place a PengVIn source checkout beside this repository, with its SDK at `../PengVIn/crates/pengvin-mod`. The tested revision is `868b0c824a88fde6517187d9b02a0397a2e3ffbc` from Radicle repository `rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b`. The manifest keeps ABI 1.4 as the minimum. The 1.9 SDK adapts to older host tables at load time. The smoke test loads one release library against all six table sizes and uses PengVIn’s station example and FFmpeg to simulate the wheel and generate test tracks.

Run these commands from the mod repository.

```sh
cargo test --locked
python3 tests/smoke.py
python3 package.py
```

The installer archive is written to `../custom-radio-linux-x86_64.zip`. Use that ZIP for installation. GitHub’s source archive contains the source code only.

## Credits

The original [GTA6 Custom Radio project](https://github.com/kunaiss/GTA-6-Custom-Radio-Station) inspired this port. The Rust mod includes code adapted from PengVIn’s station example and is licensed under GPL-3.0-or-later. It uses PengVIn’s MIT-licensed Rust SDK, Symphonia, Rubato, image and fastrand. The ZIP includes dependency notices and the GPL text in licenses/pengvin-mod/. It contains no game files or music.
