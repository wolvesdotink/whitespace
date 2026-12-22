#!/bin/bash
# Makes invitations and prints a link for each. The code after the # is what
# a person types on a phone. Run as root on the hub's server:
#
#   invite.sh <uses> <days> [how many]    each link is good for <uses> accounts
set -euo pipefail
# shellcheck source=site.example.env
. /etc/whitespace/site.env
DATABASE_URL=$(sed -n 's/^DATABASE_URL=//p' /etc/whitespace/worker.env)
export DATABASE_URL
for _ in $(seq "${3:-1}"); do
  code=$(/opt/whitespace/current/bin/ws-api --invite "${1:?uses}" "${2:?days}")
  echo "https://$APP_HOST/invitation#$code"
done
