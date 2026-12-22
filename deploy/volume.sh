#!/bin/bash
# Mounts a server's volume at /srv/whitespace, now and at every start.
#
#   volume.sh <device>
#
# Formats only a device that holds nothing but zeros, as a new volume does:
# where blkid sees no file system, there may be a damaged one that a repair
# brings back. It reads the whole device to know, once, a few minutes long.
set -euo pipefail
device=${1:?device} at=/srv/whitespace
stop() { echo "volume.sh: $*" >&2; exit 1; }
[ -b "$device" ] || stop "$device is no block device. Attach the volume, or correct its id in site.env."
mkdir -p "$at"
if mountpoint -q "$at"; then
  now=$(findmnt -nro SOURCE "$at" | tail -1)
  [ "$now" = "$(realpath "$device")" ] || stop "$now is mounted at $at, not $device. Correct site.env, or stop the services and umount $at."
else
  if ! blkid -p "$device" >/dev/null; then
    cmp -s --bytes="$(blockdev --getsize64 "$device")" "$device" /dev/zero ||
      stop "$device holds data but no file system that can be read, so nothing was changed. Repair it with e2fsck $device and run this again. Only if you know that nothing on it is needed: blkdiscard -z $device."
    mkfs.ext4 -q "$device"
  fi
  mount -t ext4 "$device" "$at"
fi
# One line, for this volume: an earlier one's would stop the services at the next start.
sed -i "\| $at |d" /etc/fstab
echo "$device $at ext4 defaults,nofail 0 2" >>/etc/fstab
systemctl daemon-reload
