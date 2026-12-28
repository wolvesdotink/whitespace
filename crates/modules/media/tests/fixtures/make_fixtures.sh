#!/usr/bin/env bash
# Makes the videos of tests/provider/renditions.rs from synthetic sources. Not
# run in CI; the videos are committed. ffmpeg n9.1-7-gb19b76de55-20261203.
#
# posted.mp4 is an original of ten seconds with key pictures at 0 and 6 and
# silent sound. The others stand for what the service that converts videos
# makes of it: pictures alone, Main profile, level 3.1, with the same key
# pictures. The tests take the clean copy of each.
set -euo pipefail
cd "$(dirname "$0")"

make() { # name, size, profile, further arguments
  local name=$1 size=$2 profile=$3
  shift 3
  ffmpeg -loglevel error -y -f lavfi -i "color=c=teal:duration=10:size=$size:rate=2" "$@" \
    -c:v libx264 -profile:v "$profile" -pix_fmt yuv420p \
    -force_key_frames 6 -sc_threshold 0 -g 999 \
    -map_metadata -1 -fflags +bitexact "$name.mp4"
}
make posted 1920x1080 high -f lavfi -i "anullsrc=r=44100:cl=mono:d=10" -c:a aac -b:a 16k
make large 1280x720 main -level 3.1
make middle 854x480 main -level 3.1
make small 640x360 main -level 3.1

# The picture of posted.mp4, for clients that publish it.
ffmpeg -loglevel error -y -f lavfi -i "color=c=teal:size=1920x1080" -frames:v 1 -q:v 31 \
  -map_metadata -1 -fflags +bitexact -flags:v +bitexact posted.jpg
