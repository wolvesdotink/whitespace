#!/bin/bash
# Makes invitations and prints a link for each. The code after the # is what
# a person types on a phone. Run as root on the hub's server:
#
#   invite.sh <uses> <days> [how many]    each link is good for <uses> accounts
set -euo pipefail
[[ $# -ge 2 && $# -le 3 && ${3:-1} =~ ^[1-9][0-9]*$ ]] || { echo "usage: invite.sh <uses> <days> [how many]" >&2; exit 2; }
# shellcheck source=site.example.env
. /etc/whitespace/site.env
DATABASE_URL=$(sed -n 's/^DATABASE_URL=//p' /etc/whitespace/worker.env)
export DATABASE_URL
for _ in $(seq "${3:-1}"); do
  code=$(/opt/whitespace/current/bin/ws-api --invite "$1" "$2")
  echo "https://$APP_HOST/invitation#$code"
done
