#!/bin/sh
# Download the benchmark corpus and decode it to the raw format olaf_c reads
# (32-bit float, little endian, mono, 16 kHz).
#
# The corpus is the 16 example recordings of librosa/data (CC BY / CC0 /
# public domain, see https://github.com/librosa/data). Decoded audio goes to
# rust/bench/corpus/ and is not committed.
#
# Needs git and ffmpeg.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
commit=d151e0470d92f6bd3c8822e0f255e4376bdf6184
src="$here/corpus/librosa-data"
out="$here/corpus/raw"

if [ ! -d "$src/.git" ]; then
  git clone --filter=blob:none --no-checkout https://github.com/librosa/data "$src"
  git -C "$src" sparse-checkout set audio
fi
git -C "$src" checkout -q "$commit"
mkdir -p "$out"

# name in the corpus <- file in librosa/data
while IFS='|' read -r name file; do
  [ -s "$out/$name.raw" ] && continue
  ffmpeg -nostdin -loglevel error -y -i "$src/audio/$file" -ac 1 -ar 16000 -f f32le "$out/$name.raw"
done <<'LIST'
147793__setuniman__sweet-waltz-0i-22mi|147793__setuniman__sweet-waltz-0i-22mi.hq.ogg
198-209-0000|198-209-0000.hq.ogg
3436-172162-0000|3436-172162-0000.hq.ogg
442789__lena-orsa__happy-music-pistachio|442789__lena-orsa__happy-music-pistachio-ice-cream-ragtime.hq.ogg
456440__inspectorj__bird-whistling-robin|456440__inspectorj__bird-whistling-robin-single-13.hq.ogg
5703-47212-0000|5703-47212-0000.hq.ogg
Hungarian_Dance_number_5_-_Allegro_in_F_|Hungarian_Dance_number_5_-_Allegro_in_F_sharp_minor_(string_orchestra).hq.ogg
Karissa_Hobbs_-_Lets_Go_Fishin|Karissa_Hobbs_-_Lets_Go_Fishin.hq.ogg
Kevin_MacLeod_-_P_I_Tchaikovsky_Dance_of|Kevin_MacLeod_-_P_I_Tchaikovsky_Dance_of_the_Sugar_Plum_Fairy.hq.ogg
Kevin_MacLeod_-_Vibe_Ace|Kevin_MacLeod_-_Vibe_Ace.hq.ogg
admiralbob77_-_Choice_-_Drum-bass|admiralbob77_-_Choice_-_Drum-bass.hq.ogg
drese-midi|drese-midi.hq.ogg
drese-tempo|drese-tempo.hq.ogg
glacier-bay-humpback|glacier-bay-humpback.hq.ogg
pibble|pibble.hq.ogg
sorohanro_-_solo-trumpet-06|sorohanro_-_solo-trumpet-06.hq.ogg
LIST
ls "$out"/*.raw | wc -l | xargs echo "decoded files:"
