#!/bin/bash
# Fills this server from the backups. Run through `RESTORE=1 setup.sh`,
# database first, then hub.
#
# The database comes back to the last moment its log reached the backups, and
# to no earlier one: this script offers none on purpose, because an account
# deleted since would come back. The files may be older or newer than the
# database: the hub removes at its start every file the database does not
# name, a deleted account's too.
#
# What it replaces stays beside it, as <name>.replaced-<time>, for the
# operator to delete.
set -euo pipefail
aside() { [ ! -e "$1" ] || mv "$1" "$1.replaced-$(date +%s)"; }

case ${1:-} in
database)
  data=/srv/whitespace/postgres
  systemctl stop postgresql@19-main
  aside "$data"
  install -d -m 700 -o postgres -g postgres "$data"
  runuser -u postgres -- pgbackrest --stanza=whitespace --type=default restore
  systemctl start postgresql@19-main
  until [ "$(runuser -u postgres -- psql -Atc 'SELECT pg_is_in_recovery()')" = f ]; do
    systemctl is-active -q postgresql@19-main
    sleep 1
  done
  systemctl start whitespace-database-backup.service
  ;;
files)
  systemctl stop ws@api 2>/dev/null || true
  aside /srv/whitespace/files
  set -a
  # shellcheck source=/dev/null
  . /etc/whitespace/restic.env
  restic restore latest --target /
  chown -R ws-api:ws-api /srv/whitespace/files
  ;;
*)
  echo "usage: restore.sh database|files" >&2
  exit 2
  ;;
esac
