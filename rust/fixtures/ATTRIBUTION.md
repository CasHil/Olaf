# Test audio

Short excerpts (mono, 16 kHz, Ogg Vorbis) used by the recorded CLI cases in
`rust/app-cases/`. Taken from [librosa/data](https://github.com/librosa/data)
(commit `d151e04`), which lists the source and license of each recording.

| File | Source | License |
| --- | --- | --- |
| `drese-midi.ogg` (0–20 s) | "Jesu geh voran" by Adam Drese, from ChoraleBricks (Balke, Berndt, Müller, TISMIR 2025), synthesized channels by Brian McFee | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `vibe-ace.ogg` (30–50 s) | "Vibe Ace" by Kevin MacLeod, Free Music Archive | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) |
| `hungarian-dance.ogg` (20–40 s) | Hungarian Dance No. 5 by Johannes Brahms, US Army Strings, Musopen | [Public Domain Mark](https://creativecommons.org/publicdomain/mark/1.0/) |
| `solo-trumpet.ogg` (0–12 s) | "Jazz Trumpet Loops Pack in F 90 bpm" by Mihai Sorohan, Freesound | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) |

Changes: each file is an excerpt of the time range shown, mixed down to mono,
resampled to 16 kHz and re-encoded as Ogg Vorbis. The benchmark corpus
(`rust/bench/fetch_corpus.sh`) is downloaded and decoded locally, not
redistributed.

## `cli/`

Used by the desktop CLI cases in `rust/cli-cases/`, so that the CLI decodes
more than one format. Each file is made from the clip of the same name above
with FFmpeg (`-bitexact`): a shorter excerpt, resampled and re-encoded. The
same sources and licenses apply.

| File | Made from | Format |
| --- | --- | --- |
| `vibe-ace.mp3` | `vibe-ace.ogg`, 8 s | MP3, 44.1 kHz stereo, with title and artist tags |
| `vibe-ace-cut.opus` | `vibe-ace.ogg`, 6 s | Opus, 48 kHz mono |
| `hungarian-dance.flac` | `hungarian-dance.ogg`, 4 s | FLAC, 24 kHz mono, with a title tag |
| `hungarian-dance-24.wav` | `hungarian-dance.ogg`, 3 s | WAV, 24-bit, 22.05 kHz mono |
| `drese-midi.wav` | `drese-midi.ogg`, 5 s | WAV, 16-bit, 11.025 kHz mono |
| `solo-trumpet.m4a` | `solo-trumpet.ogg`, 5.3 s | AAC in MP4, 44.1 kHz stereo |

`not-audio.mp3` (random bytes) and `empty.wav` (no bytes) test the errors
for files that do not decode.

## `cli-short/`

`drese-midi-short.wav` is 1.00–1.25 s of `cli/drese-midi.wav`, cut with
Python's `wave` module (WAV, 16-bit, 11.025 kHz mono), so the recorded
`print --verbose` cases stay small. The session copies it outside the
working folder, where folder commands do not see it.
