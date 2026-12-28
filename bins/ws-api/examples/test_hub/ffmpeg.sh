#!/bin/sh
# Stands in for ffmpeg in the converter of the test hub: writes the prepared
# smaller versions of posted.mp4, whatever video it reads.
made=$(dirname "$0")/../../../../crates/modules/media/tests/fixtures
while [ $# -gt 0 ]; do
  case $1 in
    *scale=1280:720:*) file=large ;;
    *scale=854:480:*) file=middle ;;
    *scale=640:360:*) file=small ;;
    -fd) cat "$made/$file.mp4" > "/proc/self/fd/$2" || exit 1 ;;
  esac
  shift
done
