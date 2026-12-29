#!/bin/bash
# Runs a heavy command in one of a few slots that all checkouts on this
# machine share, at low priority, once there is memory and disk for it.
#
#   scripts/slot.sh cargo test --locked -p ws-posts
#   scripts/slot.sh pnpm --filter @whitespace/mobile test feed-screen
#
# The command's own exit code comes back. 75 means that it was NOT RUN,
# because there was no room for 15 minutes.
#
# WS_SLOTS         how many commands run at once (default: one for each 8 GB
#                  of memory, at least 1 and at most 4)
# WS_SLOT_MEMORY   MB of memory that must be free (default 5000)
# WS_SLOT_DISK     MB of disk that must be free in this checkout (default 6000)
# WS_SLOT_WAIT     seconds to wait for that room (default 900)
set -euo pipefail

[ $# -gt 0 ] || { sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//p}' "$0" >&2; exit 64; }
# Only Linux says in /proc what is free. Elsewhere the command just runs.
[ -r /proc/meminfo ] || exec "$@"
# A command in a slot may call a script that asks for one: it has its slot.
[ -z "${WS_IN_SLOT:-}" ] || exec "$@"

root=$(cd "$(dirname "$0")/.." && pwd)
total=$(awk '/^MemTotal/{print int($2/1024)}' /proc/meminfo)
slots=${WS_SLOTS:-$((total / 8000 < 1 ? 1 : total / 8000 > 4 ? 4 : total / 8000))}
memory=${WS_SLOT_MEMORY:-5000}
disk=${WS_SLOT_DISK:-6000}
wait=${WS_SLOT_WAIT:-900}
locks=${XDG_RUNTIME_DIR:-/tmp}/whitespace-slots
mkdir -p "$locks"

# Where /tmp lies in memory, what Jest and Metro keep there takes the memory
# that the tests need. One folder for all checkouts, as /tmp is.
if [ -z "${TMPDIR:-}" ] && [ "$(stat -f -c %T /tmp)" = tmpfs ]; then
  export TMPDIR="${XDG_CACHE_HOME:-$HOME/.cache}/whitespace/tmp"
  mkdir -p "$TMPDIR"
fi

room() {
  [ "$(awk '/^MemAvailable/{print int($2/1024)}' /proc/meminfo)" -ge "$memory" ] &&
    [ "$(df -m --output=avail "$root" | tail -1)" -ge "$disk" ]
}

# A slot is a lock that the kernel lets go when its holder ends, however it
# ends. Waiting for one has no limit: whoever holds it is at work.
# Only the first in the queue looks for one, and the kernel hands the queue on
# in the order of arrival. If all looked, luck would decide, and one waited
# for 25 minutes while others came and went.
exec 8>"$locks/queue"
flock 8
while :; do
  for ((i = 1; i <= slots; i++)); do
    exec 9>"$locks/$i"
    if flock -n 9; then break 2; fi
  done
  sleep 1
done
exec 8>&-

end=$((SECONDS + wait))
until room; do
  if [ "$SECONDS" -ge "$end" ]; then
    echo "slot.sh: less than $memory MB of memory or $disk MB of disk free for $wait s, NOT RUN: $*" >&2
    exit 75
  fi
  sleep 2
done

# The command does not inherit the lock: a server it leaves behind would
# hold the slot for as long as it lives.
export WS_IN_SLOT=1
code=0
nice -n 10 "$@" 9>&- || code=$?
exit "$code"
