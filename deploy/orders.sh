#!/bin/bash
# Rings the people on call while a mail lies in the inbox of the address for
# authorities: an order to remove terrorist content leaves one hour. Whoever
# has dealt with a mail moves it to another folder, and that ends its calls.
# Each mail is called out at once and after 10 minutes to the first address of
# WAKE_URLS, after 20, 40 and 60 minutes and then every hour to all of them.
# Asks the mailbox for numbers and times of arrival alone, never for a sender
# or a word. Runs from whitespace-orders.timer on the database server, as a
# user that systemd makes for it, the only one but root to get the password.
set -euo pipefail
cd "$STATE_DIRECTORY"
# NOW lets a drill see the calls of a later minute.
now=${NOW:-$(date +%s)} failed=0

# `UID FETCH` of an empty inbox is no error, unlike `FETCH`.
if curl -fsS --max-time 20 -K "$CREDENTIALS_DIRECTORY/orders.curl" --url "$ORDERS_MAILBOX" -X 'UID FETCH 1:* (UID INTERNALDATE)' >answer; then
  while read -r line; do
    [[ $line =~ INTERNALDATE\ \"([^\"]+)\" ]] || continue
    at=$(date -d "${BASH_REMATCH[1]}" +%s)
    [[ $line =~ UID\ ([0-9]+) ]]
    echo "${BASH_REMATCH[1]} $at"
  done <answer >mails.new
  mv mails.new mails
  rm -f away
else
  # The mails of the last answer are called out as before. The unit fails, so
  # watch.sh tells ALERT_URL when this begins and when it is over.
  failed=1
  [ -e away ] || echo "$now" >away
fi

# Which call a mail that came at $1 is due.
call() {
  local minutes=$(((now - $1) / 60))
  if ((minutes < 10)); then echo 1; elif ((minutes < 20)); then echo 2; elif ((minutes < 40)); then echo 3; else echo $((4 + minutes / 60)); fi
}
{
  [ ! -e mails ] || while read -r uid at; do echo "$uid $at $(call "$at")"; done <mails
  # Nobody would hear of an order now.
  [ ! -e away ] || (($(<away) + 600 > now)) || echo "away $(<away) 1"
} >due

# The line for the calls in the file $1: how many mails wait and since when,
# in minutes, since a server's clock is not the one beside somebody's bed.
line() {
  awk -v now="$now" -v host="$(hostname)" '
    { age = int((now - $2) / 60) }
    $1 == "away" { away = "nobody can tell whether an authority wrote: the mailbox has not answered for " age " minutes. Look into it yourself"; next }
    { mails++; if (mails == 1 || age > oldest) oldest = age; if (mails == 1 || age < newest) newest = age }
    END {
      if (mails) wait = "mails to the address for authorities wait: " mails ", the oldest for " oldest " minutes, the newest for " newest ". An order about terrorist content leaves 60"
      print host ": " wait (mails && away ? "; " : "") away
    }' "$1"
}

# The first person gets every call, the others from the third on, or as soon
# as nobody before them can be reached. Each has a file with what their last
# call said, written only once it arrived: a failed one is tried again.
from=1 person=0
for url in ${WAKE_URLS//,/ }; do
  person=$((person + 1))
  awk -v from="$from" '$3 >= from' due >mine
  from=3
  [ -e "told.$person" ] || : >"told.$person"
  grep -qvxFf "told.$person" mine || continue
  if curl -fsS --max-time 20 -o /dev/null --data-raw "$(line mine)" "$url"; then mv mine "told.$person"; else failed=1 from=1; fi
done
exit "$failed"
