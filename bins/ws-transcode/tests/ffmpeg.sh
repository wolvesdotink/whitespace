#!/bin/sh
# Stands in for ffmpeg: does what the "video" on its standard input says, with
# the files it is to write as $1 and $2 and all it was given in $given.
given=$(echo "$*" | sed 's/-fd [0-9]*/-fd N/g'; env)
files=
while [ $# -gt 0 ]; do
  [ "$1" = -fd ] && files="$files /proc/self/fd/$2"
  shift
done
set -- $files
eval "$(cat)"
