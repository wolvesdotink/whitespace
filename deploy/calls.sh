# shellcheck shell=bash
# When the people on call are rung, and how. orders.sh reads this for a mail
# of an authority, cases.sh for an order that a moderator entered from one.
# Each waits from the arrival of the mail, and is called out at once and after
# 10 minutes to the first address of WAKE_URLS, after 20, 40 and 60 minutes and
# then every hour to all of them.

# NOW lets a drill see the calls of a later minute.
now=${NOW:-$(date +%s)}

# Which call was due at $2 for what waits since $1.
call() {
  local minutes=$((($2 - $1) / 60))
  if ((minutes < 10)); then echo 1; elif ((minutes < 20)); then echo 2; elif ((minutes < 40)); then echo 3; else echo $((4 + minutes / 60)); fi
}

# The line for the calls in the file $1: how many of $2 wait and since when,
# in minutes, since a server's clock is not the one beside somebody's bed.
line() {
  awk -v now="$now" -v host="$(hostname)" -v what="$2" '
    { age = int((now - $2) / 60) }
    $1 == "away" { away = "nobody can tell whether an authority wrote: the mailbox has not answered for " age " minutes. Look into it yourself"; next }
    { waiting++; if (waiting == 1 || age > oldest) oldest = age; if (waiting == 1 || age < newest) newest = age }
    END {
      if (waiting) wait = what ": " waiting ", the oldest for " oldest " minutes, the newest for " newest ". An order about terrorist content leaves 60"
      if (what ~ /^matches/) sub(/\. An order[^;]*$/, "", wait)
      print host ": " wait (waiting && away ? "; " : "") away
    }' "$1"
}

# Makes the calls in the file `due`, a line for each of $1 that waits: its
# name, since when, and which call is due. The first person gets every call,
# the others from the third on, or as soon as nobody before them can be
# reached. Each has a file with what their last call said, written only once it
# arrived: a failed one is tried again. Fails if one failed.
ring() {
  local from=1 person=0 missed=0 url
  for url in ${WAKE_URLS//,/ }; do
    person=$((person + 1))
    awk -v from="$from" '$3 >= from' due >mine
    from=3
    [ -e "told.$person" ] || : >"told.$person"
    grep -qvxFf "told.$person" mine || continue
    if curl -fsS --max-time 20 -o /dev/null --data-raw "$(line mine "$1")" "$url"; then mv mine "told.$person"; else missed=1 from=1; fi
  done
  return "$missed"
}
