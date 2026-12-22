#!/bin/bash
# Installs a packed release on fresh servers and shows that it works, that
# it survives a restart, and that a lost hub and a lost database come back
# from the backups without the account deleted since. The servers are three
# containers with systemd: the database, the hub with its worker, and the
# box the backups go to. Needs Docker, Node 24 and the installed workspace.
#
#   deploy/prove/run.sh <whitespace-version.tar.gz> <folder of keys.sh>
#
# The release must be built for https://hub.example.org and the folder's root
# key. KEEP=1 leaves the containers running.
set -euo pipefail
archive=$(realpath "$1") keys=$(realpath "$2") net=172.31.250
cd "$(dirname "$0")"
work=$(mktemp -d)
export HUB_IP=$net.3 STATE=$work/state.json ROOT_PUBLIC=$keys/root/root.public NODE_EXTRA_CA_CERTS=$work/ca.crt
say() { printf '%4ss  %s\n' "$SECONDS" "$*"; }
clean() { docker rm -fv whitespace-prove-{database,hub,box} >/dev/null 2>&1 || true; docker network rm whitespace-prove >/dev/null 2>&1 || true; }
on() { local server=$1; shift; docker exec -i "whitespace-prove-$server" "$@"; }
trap '[ -n "${KEEP:-}" ] || clean; rm -rf "$work"' EXIT
fails() { ! "$@" >/dev/null 2>&1 || { echo "should have failed: $*" >&2; exit 1; }; }

# systemd needs to mount and to write its own cgroup; nothing of the machine
# outside is writable to it.
server() {
  docker run -d --name "whitespace-prove-$1" --hostname "$1" --network whitespace-prove --ip "$net.$2" --cgroupns=private \
    --security-opt writable-cgroups=true --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
    --cap-add SYS_ADMIN --cap-add NET_ADMIN --tmpfs /run --tmpfs /tmp -v /srv/whitespace whitespace-prove >/dev/null
}
# What docs/deploy.md does with scp and ssh.
setup() {
  local server=$1 restore=$2; shift 2
  docker cp -q "$keys/$server/." "whitespace-prove-$server:/etc/whitespace"
  on "$server" tar -xzf - -C /root <"$archive"
  on "$server" sh -c "until systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded'; do sleep 0.2; done; RESTORE=$restore /root/whitespace-*/deploy/setup.sh $*" \
    >"$work/$server.log" 2>&1 || { tail -30 "$work/$server.log" >&2; return 1; }
}
both() {
  server database 2; server hub 3
  # Side by side: ws-api tries again until its database is there.
  setup database "$1" database & local first=$!
  setup hub "$1" hub worker
  wait "$first"
  on hub cat /var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt >"$work/ca.crt"
}

clean
docker build -q -t whitespace-prove . >/dev/null
docker network create --subnet "$net.0/24" whitespace-prove >/dev/null
server box 4
on box sh -c 'useradd -m -d /box example && mkdir -p /run/sshd /box/.ssh && ssh-keygen -A && /usr/sbin/sshd -p 23' >/dev/null
cat "$keys"/secrets/*.ssh.pub | on box sh -c 'cat >/box/.ssh/authorized_keys'
on box python3 -c 'import http.server as h, sys, os
class H(h.BaseHTTPRequestHandler):
    log_message = lambda *_: None
    def do_POST(s):
        open("/alerts", "ab").write(s.rfile.read(int(s.headers["Content-Length"])) + b"\n"); s.send_response(204); s.end_headers()
if os.fork() == 0: h.HTTPServer(("", 8000), H).serve_forever()' 2>/dev/null
cat >"$work/site.env" <<EOF
HUB_HOST=hub.example.org
APP_HOST=app.example.org
ADMIN_HOST=admin.example.org
DATABASE_IP=$net.2
APP_IPS=$net.3
HUB_VOLUME=
DATABASE_VOLUME=
BACKUP_HOST=$net.4
BACKUP_PORT=23
BACKUP_USER=example
BACKUP_PATH=/box/backups
ALERT_URL=http://$net.4:8000
TLS_ISSUER=internal
TLS_WARN_HOURS=0
EOF
on box ssh-keyscan -p 23 "$net.4" >"$keys/backup.known_hosts" 2>/dev/null
../keys.sh pack "$keys" "$work/site.env"

both ""
say "installed on two new servers"
node client.mjs publish
node client.mjs check anna ben
say "two sign-ups, each with a post and a photo, through the proxy"
node browser.mjs
say "both web apps work under their security headers, and the app posts a photo"
# The client offers a key for the classical group only and names ML-KEM second.
openssl s_client -connect "$HUB_IP:443" -servername hub.example.org -groups X25519:X25519MLKEM768 -brief </dev/null 2>&1 | grep -q 'group: X25519MLKEM768'
[ "$(on box curl -sk -o /dev/null -w '%{http_code}' --resolve "hub.example.org:443:$HUB_IP" https://hub.example.org/readyz)" = 404 ]
for closed in "$net.2/5432" "$HUB_IP/80"; do fails on box timeout 2 bash -c "</dev/tcp/$closed"; done
fails on hub runuser -u ws-worker -- cat /etc/whitespace/api.env
say "ML-KEM is preferred; the probes, the database, port 80 and the secrets are closed"

on hub systemctl stop ws@api
node client.mjs check anna ben & reader=$!
while kill -0 "$reader" && ! on hub ss -tnH state established '( sport = :443 )' | grep -q .; do sleep 0.1; done
on hub systemctl restart ws@api ws@worker
wait "$reader"
say "a restart is a wait, not an error"

first=$(on hub cat /opt/whitespace/current/VERSION)
../keys.sh certify "$keys" >/dev/null
../keys.sh pack "$keys" "$work/site.env"
docker cp -q "$keys/hub/." whitespace-prove-hub:/etc/whitespace
on hub sh -c 'cp -r /root/whitespace-* /root/next && cd /root/next && echo next >VERSION && sed -i "\| ./VERSION|d" SHA256SUMS && sha256sum ./VERSION >>SHA256SUMS && deploy/setup.sh hub worker' >"$work/hub.log" 2>&1
[ "$(on hub readlink /opt/whitespace/current)" = /opt/whitespace/releases/next ]
node client.mjs check anna ben
on hub "/opt/whitespace/releases/$first/deploy/setup.sh" hub worker >"$work/hub.log" 2>&1
[ "$(on hub readlink /opt/whitespace/current)" = "/opt/whitespace/releases/$first" ]
node client.mjs check anna ben
say "an update with renewed certificates, and the way back"

on hub systemctl start whitespace-files-backup
node client.mjs delete ben
on hub /opt/whitespace/check.sh
on database /opt/whitespace/check.sh
say "nothing overdue; the backup of the files still holds ben's photo"
docker rm -fv whitespace-prove-{database,hub} >/dev/null
both 1
node client.mjs check anna --gone ben
# Anna's photo and the one the app posted.
[ "$(on hub sh -c 'ls /srv/whitespace/files/objects | wc -l')" = 2 ]
say "both servers lost and restored: anna's post and photo are back, ben is not"

later() { on "$1" sh -c "NOW=\$((\$(date +%s) + $2 * 86400)) /opt/whitespace/check.sh" >/dev/null || true; }
later hub 21
later database 2
for overdue in "media key's certificate" "backup of the files" "backup of the database"; do on box grep -q "$overdue" /alerts; done
say "an overdue certificate and overdue backups reach the operator"

code() { curl -s -o /dev/null -w '%{http_code}' --cacert "$work/ca.crt" --resolve "hub.example.org:443:$HUB_IP" -X POST "$@" https://hub.example.org/identity/reservations; }
for i in $(seq 100); do code -H "X-Forwarded-For: 198.51.100.$i" >/dev/null; done
[ "$(code -H 'X-Forwarded-For: 198.51.100.200')" = 429 ]
[ "$(on box curl -sk -o /dev/null -w '%{http_code}' -X POST --resolve "hub.example.org:443:$HUB_IP" https://hub.example.org/identity/reservations)" != 429 ]
say "a made-up X-Forwarded-For does not escape the rate limit, and spends nobody else's"

on hub systemctl stop ws@api
[ "$(code)" = 502 ]
fails on hub sh -c "journalctl -u caddy | grep -F $net.1"
for server in hub database; do
  on "$server" journalctl --no-pager -o cat >"$work/journal"
  for secret in "$keys"/secrets/*.{seed,key,password}; do fails grep -qFf "$secret" "$work/journal"; done
done
say "no secret in a journal, no visitor's address in the proxy's"
