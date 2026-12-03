#!/usr/bin/env bash
# Synthetic intro/credits fixtures (Phase 3 Cycle 6).
#
#   TV/Prism Signal/Season 01/Prism Signal - S01E0{1,2,3}.webm
#     Three 80 s episodes (VP9 160x90 + Opus). Each = unique noise, then ONE identical 20 s
#     "theme" at a different offset (5 s, 12.25 s, 0.75 s), unique noise, and the same 15 s
#     credits tail. Offsets are deliberately off the analysis hop grid.
#   TV/Prism Signal/Season 02/Prism Signal - S02E01.webm
#     A 60 s episode with container chapters: "Previously on Prism Signal", "Intro",
#     "The Story", "End Credits".
#   Every episode has a Kodi-style .nfo (tmdbid 9100) so identification works offline.
#   ground_truth.json records the expected ranges in seconds.
set -euo pipefail
OUT_DIR="${1:?usage: generate_intro_fixtures.sh <out_dir>}"
S1="$OUT_DIR/TV/Prism Signal/Season 01"
S2="$OUT_DIR/TV/Prism Signal/Season 02"
mkdir -p "$S1" "$S2"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/prism-intro-fixtures.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

ff() { ffmpeg -hide_banner -loglevel error -nostdin -y "$@"; }

# A tune: two notes change every 250 ms (pseudo-random but deterministic).
tune() { # $1=out $2=seconds $3=seed
  local f1="600+500*sin(floor(t*4)*12.9898+$3)" f2="900+700*sin(floor(t*4)*78.233+$3*2)"
  ff -f lavfi -i "aevalsrc=0.30*sin(2*PI*($f1)*t)+0.22*sin(2*PI*($f2)*t):s=48000:d=$2" -ac 1 -c:a pcm_s16le "$1"
}
tune "$WORK/intro.wav" 20 1
tune "$WORK/credits.wav" 15 7

episode() { # $1=out $2=intro_offset $3=seed
  local total=80 body
  body=$(python3 -c "print(f'{80 - $2 - 20 - 15:.3f}')")
  ff -f lavfi -i "anoisesrc=d=$2:c=pink:r=48000:a=0.25:s=$3" \
     -i "$WORK/intro.wav" \
     -f lavfi -i "anoisesrc=d=$body:c=brown:r=48000:a=0.35:s=$(($3 + 100))" \
     -i "$WORK/credits.wav" \
     -f lavfi -i "testsrc2=size=160x90:rate=5:duration=$total" \
     -filter_complex "[0:a]aformat=sample_rates=48000:channel_layouts=mono[a0];[1:a]aformat=sample_rates=48000:channel_layouts=mono[a1];[2:a]aformat=sample_rates=48000:channel_layouts=mono[a2];[3:a]aformat=sample_rates=48000:channel_layouts=mono[a3];[a0][a1][a2][a3]concat=n=4:v=0:a=1[a]" \
     -map 4:v -map "[a]" -c:v libvpx-vp9 -b:v 40k -deadline realtime -cpu-used 8 -g 10 \
     -c:a libopus -b:a 48k -t "$total" "$1"
}

nfo() { # $1=path $2=title $3=season $4=episode
  cat > "$1" <<NFO
<?xml version="1.0" encoding="UTF-8"?>
<episodedetails><title>$2</title><season>$3</season><episode>$4</episode><tmdbid>9100</tmdbid></episodedetails>
NFO
}

OFFSETS=(5 12.25 0.75)
TITLES=("Signal One" "Signal Two" "Signal Three")
for i in 0 1 2; do
  n=$((i + 1))
  f="$S1/Prism Signal - S01E0$n.webm"
  episode "$f" "${OFFSETS[$i]}" "$((n * 11))"
  nfo "${f%.webm}.nfo" "${TITLES[$i]}" 1 "$n"
done

# Season 2: one episode with chapter markers.
cat > "$WORK/chapters.txt" <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=8000
title=Previously on Prism Signal
[CHAPTER]
TIMEBASE=1/1000
START=8000
END=23500
title=Intro
[CHAPTER]
TIMEBASE=1/1000
START=23500
END=48000
title=The Story
[CHAPTER]
TIMEBASE=1/1000
START=48000
END=60000
title=End Credits
META
f="$S2/Prism Signal - S02E01.webm"
ff -f lavfi -i "anoisesrc=d=60:c=pink:r=48000:a=0.25:s=5" -f lavfi -i "testsrc2=size=160x90:rate=5:duration=60" \
   -i "$WORK/chapters.txt" -map 1:v -map 0:a -map_metadata 2 -map_chapters 2 \
   -c:v libvpx-vp9 -b:v 40k -deadline realtime -cpu-used 8 -g 10 -c:a libopus -b:a 48k -t 60 "$f"
nfo "${f%.webm}.nfo" "Chaptered Return" 2 1

cat > "$OUT_DIR/ground_truth.json" <<'JSON'
{
  "show": "Prism Signal",
  "season1": [
    {"file": "Prism Signal - S01E01.webm", "title": "Signal One", "episode": 1, "intro": [5.0, 25.0], "credits": [65.0, 80.0]},
    {"file": "Prism Signal - S01E02.webm", "title": "Signal Two", "episode": 2, "intro": [12.25, 32.25], "credits": [65.0, 80.0]},
    {"file": "Prism Signal - S01E03.webm", "title": "Signal Three", "episode": 3, "intro": [0.75, 20.75], "credits": [65.0, 80.0]}
  ],
  "chaptered": {"file": "Prism Signal - S02E01.webm", "title": "Chaptered Return", "season": 2, "episode": 1,
                "recap": [0.0, 8.0], "intro": [8.0, 23.5], "credits": [48.0, 60.0]}
}
JSON
echo "intro fixtures written to $OUT_DIR"
