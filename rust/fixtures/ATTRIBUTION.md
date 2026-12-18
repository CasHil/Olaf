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
