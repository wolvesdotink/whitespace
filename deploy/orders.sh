#!/bin/bash
# Rings the people on call while a mail lies in the inbox of the address for
# authorities: an order to remove terrorist content leaves one hour. Whoever
# has dealt with a mail moves it to another folder, and that ends its calls.
# calls.sh says when each comes. Asks the mailbox for numbers and times of
# arrival alone, never for a sender or a word. Runs from
# whitespace-orders.timer on the database server, as a user that systemd makes
# for it, the only one but root to get the password.
set -euo pipefail
# shellcheck source=calls.sh
. "${0%/*}/calls.sh"
cd "$STATE_DIRECTORY"
failed=0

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

{
  [ ! -e mails ] || while read -r uid at; do echo "$uid $at $(call "$at" "$now")"; done <mails
  # Nobody would hear of an order now.
  [ ! -e away ] || (($(<away) + 600 > now)) || echo "away $(<away) 1"
} >due

ring "mails to the address for authorities wait" || failed=1
exit "$failed"
