#!/bin/bash
# Installs a packed release on fresh servers and shows that it works, that
# it survives a restart, and that a lost hub and a lost database come back
# from the backups without the account deleted since. Then it adds the server
# that converts videos. The servers are containers with systemd: the database,
# the hub with its worker, the transcoder, and the box that takes the backups,
# the alerts and the mail for authorities and answers for the comments'
# reviewer. Needs Docker, Node 24 and the installed workspace. A line with NOT
# CHECKED names what this machine could not show; in GitHub's CI the run fails
# there.
#
#   deploy/prove/run.sh <whitespace-version.tar.gz> <folder of keys.sh>
#
# The release must be built for https://hub.example.org,
# https://app.example.org and the folder's root key. KEEP=1 leaves the containers running.
set -euo pipefail
archive=$(realpath "$1") keys=$(realpath "$2") net=172.31.250
cd "$(dirname "$0")"
work=$(mktemp -d)
export HUB_IP=$net.3 STATE=$work/state.json ROOT_PUBLIC=$keys/root/root.public NODE_EXTRA_CA_CERTS=$work/ca.crt
say() { printf '%4ss  %s\n' "$SECONDS" "$*"; }
# The loop device belongs to the machine's kernel: it goes before its container does.
clean() { docker exec whitespace-prove-box sh -c 'umount /srv/whitespace; losetup -nO NAME -j /volume | xargs -r losetup -d' >/dev/null 2>&1 || true; docker rm -fv whitespace-prove-{database,hub,box,transcoder} >/dev/null 2>&1 || true; docker network rm whitespace-prove >/dev/null 2>&1 || true; }
on() { local server=$1; shift; docker exec -i "whitespace-prove-$server" "$@"; }
trap '[ -n "${KEEP:-}" ] || clean; rm -rf "$work"' EXIT
fails() { ! "$@" >/dev/null 2>&1 || { echo "should have failed: $*" >&2; exit 1; }; }

# systemd needs to mount and to write its own cgroup; nothing of the machine
# outside is writable to it. The box gets a loop device, to stand for a volume.
server() {
  local name=$1 ip=$2; shift 2
  docker run -d --name "whitespace-prove-$name" --hostname "$name" --network whitespace-prove --ip "$net.$ip" --add-host "hub.example.org:$net.3" --add-host "mail.example.org:$net.4" --cgroupns=private \
    --security-opt writable-cgroups=true --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
    --cap-add SYS_ADMIN --cap-add NET_ADMIN --tmpfs /run --tmpfs /tmp "$@" whitespace-prove >/dev/null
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
  server database 2 -v /srv/whitespace; server hub 3 -v /srv/whitespace
  # Side by side: ws-api tries again until its database is there.
  setup database "$1" database & local first=$!
  setup hub "$1" hub worker
  wait "$first"
  on hub cat /var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt >"$work/ca.crt"
  on database sh -c 'cat >/usr/local/share/ca-certificates/mail.crt' <"$work/mail.crt"
  for server in hub database; do on "$server" sh -c 'cat >/usr/local/share/ca-certificates/proof.crt && update-ca-certificates' <"$work/ca.crt" >/dev/null 2>&1; done
}
# One look by hand, without the second one that lets a restart pass. The timer
# is stopped, so that nothing else tells meanwhile. What its own look made of
# a server without the proof's certificate or the box is no fault.
watch() { on "$1" sh -c 'systemctl stop whitespace-watch.timer whitespace-watch.service; systemctl reset-failed whitespace-watch.service 2>/dev/null; mkdir -p /var/lib/whitespace-watch; STATE_DIRECTORY=/var/lib/whitespace-watch AGAIN=0 /opt/whitespace/watch.sh'; }
# Whether another look at server $1 sends the line $2, $3 times.
seen() {
  local before after
  before=$(on box grep -cxF "$1: $2" /alerts || true)
  watch "$1"
  after=$(on box grep -cxF "$1: $2" /alerts || true)
  [ $((after - before)) = "$3" ]
}

clean
if [ "${PROVE_PREBUILT_IMAGE:-}" != "1" ] || ! docker image inspect whitespace-prove >/dev/null 2>&1; then
  docker build -q -t whitespace-prove . >/dev/null
fi
docker network create --subnet "$net.0/24" whitespace-prove >/dev/null
server box 4 --device /dev/loop-control --device-cgroup-rule 'b 7:* rwm'
on box sh -c 'useradd -m -d /box example && mkdir -p /run/sshd /box/.ssh && ssh-keygen -A && /usr/sbin/sshd -p 23' >/dev/null
cat "$keys"/secrets/*.ssh.pub | on box sh -c 'cat >/box/.ssh/authorized_keys'
openssl rand -hex 32 | tee "$keys/secrets/reviewer.token" | on box sh -c 'cat >/token'
on box python3 -c 'import http.server as h, sys, os, json
class H(h.BaseHTTPRequestHandler):
    log_message = lambda *_: None
    def do_POST(s):
        name = s.path.replace("/", ".").rstrip(".")
        body, code, verdict = s.rfile.read(int(s.headers["Content-Length"])), 200, {"content": "{\"verdict\":\"pass\",\"reason\":null}"}
        if s.path.startswith("/v1/"): code = 200 if s.headers["Authorization"] == "Bearer " + open("/token").read().strip() else 401
        elif os.path.exists("/deaf" + name): code = 500
        else: open("/alerts" + name, "ab").write(body + b"\n")
        s.send_response(code); s.end_headers(); s.wfile.write(json.dumps({"choices": [{"finish_reason": "stop", "message": verdict}]}).encode())
if os.fork() == 0: h.HTTPServer(("", 8000), H).serve_forever()' 2>/dev/null
# The mailbox for authorities. A mail's time of arrival is that of its file.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=mail.example.org -addext subjectAltName=DNS:mail.example.org \
  -keyout "$work/mail.key" -out "$work/mail.crt" 2>/dev/null
cat "$work"/mail.{key,crt} | on box sh -c 'cat >/etc/ssl/mail.pem; if ! command -v dovecot >/dev/null 2>&1; then export DEBIAN_FRONTEND=noninteractive; apt-get update -q && apt-get install -qy --no-install-recommends dovecot-imapd; fi' >/dev/null 2>&1
on box sh -c 'cat >/etc/dovecot/dovecot.conf; mkdir -p /box/mail/cur /box/mail/.Junk/cur /box/mail/.Done/cur; chown -R example: /box/mail; systemctl restart dovecot' <<'EOF'
dovecot_config_version = 2.4.0
dovecot_storage_version = 2.4.0
protocols = imap
mail_driver = maildir
mail_path = /box/mail
ssl_server_cert_file = /etc/ssl/mail.pem
ssl_server_key_file = /etc/ssl/mail.pem
passdb static {
  password = "pass \"\\word"
}
userdb static {
  fields {
    uid = example
    gid = example
    home = /box
  }
}
EOF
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
ORDERS_MAILBOX=imaps://mail.example.org/INBOX
ORDERS_SPAM=Junk
ORDERS_USER=orders@example.org
WAKE_URLS=http://$net.4:8000/first,http://$net.4:8000/second
TLS_ISSUER=internal
TLS_WARN_HOURS=0
WS_API_SIGN_UP=invited
DISK_WARN_PERCENT=100
WS_WEB_PUSH_CONTACT=mailto:push@example.org
WS_REVIEWER_URL=http://$net.4:8000
WS_REVIEWER_MODEL=stand-in
WS_REPORTER_CONTACT_DAYS=200
EOF
on box ssh-keyscan -p 23 "$net.4" >"$keys/backup.known_hosts" 2>/dev/null
cp -r ../../apps/mobile/e2e/support/legal-texts "$keys/"
# As an earlier `keys.sh new` left the folder.
rm -f "$keys"/secrets/{web-push.key,orders.password}
fails ../keys.sh pack "$keys" "$work/site.env"
printf '%s\n' 'pass "\word' >"$keys/secrets/orders.password"
../keys.sh pack "$keys" "$work/site.env"
fails grep WS_REVIEWER "$keys/hub/api.env"
grep -qx WS_REPORTER_CONTACT_DAYS=200 "$keys/hub/worker.env"
# The servers of this run never get this access: the hub would ask Shield.
printf '%s\n' 'pass "\word' >"$keys/secrets/shield.password"
fails ../keys.sh pack "$keys" "$work/site.env"
(cat "$work/site.env" && echo WS_SHIELD_USER=x) >"$work/leak.env"
../keys.sh pack "$keys" "$work/leak.env"
grep -qxF 'WS_SHIELD_PASSWORD="pass \"\\word"' "$keys/hub/api.env"
fails grep -r WS_SHIELD_PASSWORD "$keys/hub/worker.env" "$keys/database" "$keys/transcoder"
rm "$keys/secrets/shield.password"
fails ../keys.sh pack "$keys" "$work/leak.env"
../keys.sh pack "$keys" "$work/site.env"
# Nor a mail provider.
mail=$'WS_MAIL_HOST=mail.example.org\nWS_MAIL_USER=hub\nWS_MAIL_FROM=hub@example.org'
(cat "$work/site.env" && echo "$mail") >"$work/leak.env"
fails ../keys.sh pack "$keys" "$work/leak.env"
printf '%s\n' 'pass "\word' >"$keys/secrets/mail.password"
fails ../keys.sh pack "$keys" "$work/site.env"
../keys.sh pack "$keys" "$work/leak.env"
grep -qxF 'WS_MAIL_PASSWORD="pass \"\\word"' "$keys/hub/worker.env"
for process in api worker; do grep -qx 'WS_HUB_EMAIL_KEY=[0-9a-f]\{64\}' "$keys/hub/$process.env"; done
fails grep -r WS_MAIL_ "$keys/hub/api.env"
grep -qx 'WS_MAIL_APP_URL=https://app.example.org' "$keys/hub/worker.env"
fails grep -r 'WS_MAIL_PASSWORD\|WS_HUB_EMAIL_KEY' "$keys/database" "$keys/transcoder"
rm "$keys/secrets/mail.password"
../keys.sh pack "$keys" "$work/site.env"
(cat "$work/site.env" && echo ' export WS_HUB_FRANKING_KEY=x') >"$work/leak.env"
fails ../keys.sh pack "$keys" "$work/leak.env"
sed s/imaps:/imap:/ "$work/site.env" >"$work/leak.env"
fails ../keys.sh pack "$keys" "$work/leak.env"

volume() { on box bash -s "$1" <../volume.sh; }
device=$(on box sh -c 'truncate -s 300M /volume; d=$(losetup -f | cut -d" " -f1); [ -b "$d" ] || mknod "$d" b 7 "${d#/dev/loop}"; losetup "$d" /volume; echo "$d"
  mknod /dev/other b 7 9999; echo "/dev/gone /srv/whitespace ext4 defaults,nofail 0 2" >/etc/fstab')
volume "$device"
[ "$(on box grep /srv/whitespace /etc/fstab)" = "$device /srv/whitespace ext4 defaults,nofail 0 2" ]
refused() { ! volume "$1" 2>"$work/refused" && grep -q "$2" "$work/refused"; }
refused /dev/other 'is mounted at'
# Its superblock is lost, and a repair finds the photo again.
on box sh -c "echo photo >/srv/whitespace/photo; umount /srv/whitespace; dd if=/dev/zero of=$device bs=4k count=1 conv=fsync status=none"
refused "$device" 'nothing was changed'
on box e2fsck -fy "$device" >/dev/null 2>&1 || [ $? = 1 ]
volume "$device"
on box grep -q photo /srv/whitespace/photo
say "an empty volume is formatted, a damaged or a foreign one is not"

both ""
# What the operator reads of ws-api and of ws-worker.
web_push() { [ "$(grep -c "\"browsers_and_distributors\":$1" "$work/hub.log")" = 2 ]; }
web_push false
say "installed on two new servers"
# The files that let phones open links, each with its status, type and encoding.
links() {
  for file in apple-app-site-association assetlinks.json; do
    curl -s --cacert "$work/ca.crt" --resolve "app.example.org:443:$HUB_IP" -H 'Accept-Encoding: gzip' \
      -w '%{http_code} %{content_type}%header{content-encoding}\n' "https://app.example.org/.well-known/$file"
  done
}
[ "$(links | grep -c '^404 ')" = 2 ]
invite() { on hub /opt/whitespace/current/deploy/invite.sh "$@"; }
fails invite 3 1 many
INVITATION=$(invite 3 1)
export INVITATION
on box touch /deaf
node client.mjs publish
node client.mjs check anna ben
say "two sign-ups, each with a post and a photo, and a reviewed comment, through the proxy"
# How the answer to $2 of the host $1 is packed for a browser.
packed() {
  curl -s -o /dev/null --cacert "$work/ca.crt" --resolve "$1.example.org:443:$HUB_IP" -H 'Accept-Encoding: gzip, deflate, br, zstd' \
    -w '%header{content-encoding}' "https://$1.example.org$2"
}
script=$(on hub sh -c 'grep -o "/_expo/static/js/web/[^\"]*" /opt/whitespace/current/app/index.html')
[ "$(packed app "$script") $(packed app /) $(packed hub /posts/explore)" = "br br gzip" ]
say "the web app arrives as the release packed it, and the hub's answers arrive packed"
fails on database systemctl start whitespace-cases
on box rm /deaf
# The alert, and how often it has arrived after another run. systemd refuses
# a sixth start within ten seconds unless the count is reset.
told() { on database sh -c 'systemctl reset-failed whitespace-cases; systemctl start whitespace-cases' && [ "$(on box grep -cx "database: waiting for a moderator: $1" /alerts)" = "$2" ]; }
report='cases 1, complaints 0; reported as a danger to a child, to life or to safety: no; reported as against the law: yes; orders without an answer for a day: 0; orders after which a person is to be told: 0'
told "$report" 1
told "$report" 1
on database touch -d '25 hours ago' /var/lib/whitespace-cases/told
told "$report" 2
on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"UPDATE moderation.reports SET category = 'self_harm'"
told "${report/safety: no/safety: yes}" 1
on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"SET search_path = moderation; UPDATE cases SET state = 'closed';
INSERT INTO decisions SELECT case_id, 'no_action', NULL, NULL, NULL, 'x', 'report', false, 'platform', NULL, case_id, 0, false, false FROM cases;
INSERT INTO complaints (complaint_id, case_id, party, received_at, explanation, state) SELECT case_id, case_id, 'author', 0, 'x', 'open' FROM cases"
report='cases 0, complaints 1; reported as a danger to a child, to life or to safety: no; reported as against the law: no; orders without an answer for a day: 0; orders after which a person is to be told: 0'
told "$report" 1
say "a case and a complaint reach the operator, once each, again after a day, when somebody reports a danger, and again after a failed alert"
# What a login could do that may switch the log's triggers off.
staff_log() { on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"SET session_replication_role = replica; $1"; }
fits() { on database sh -c 'systemctl reset-failed whitespace-staff-log; systemctl start whitespace-staff-log'; }
staff_log "INSERT INTO staff.log SELECT n, 0, NULL, 'enrol_first_owner', '\x00', sha256('a'), sha256('b') FROM generate_series(1, 2) n"
fits
staff_log "UPDATE staff.log SET actor = decode(repeat('00', 16), 'hex') WHERE seq = 1"
fails fits
fails on database /opt/whitespace/staff-log.sh compare
staff_log "UPDATE staff.log SET actor = NULL WHERE seq = 1"
fits
say "an entry of the staff log that was changed in the database is noticed"
changes() { on database sh -c 'systemctl reset-failed whitespace-staff-changes; systemctl start whitespace-staff-changes'; }
on database sh -c 'systemctl stop whitespace-staff-changes.timer; systemctl start whitespace-staff-changes'
staff_log "INSERT INTO staff.members VALUES ('\x$(printf 'aa%.0s' {1..16})', 0);
INSERT INTO staff.roles SELECT staff, 'owner' FROM staff.members;
INSERT INTO staff.log SELECT 3, 1798100000, staff, 'set_roles', staff, sha256('a'), sha256('b') FROM staff.members"
on box touch /deaf
fails changes
on box rm /deaf
changes
changes
[ "$(on box grep -c "^database: staff: member $(printf 'aa%.0s' {1..16}) changed the roles of member $(printf 'aa%.0s' {1..16}) at 2026-12-24 08:13 UTC, now owner\." /alerts)" = 1 ]
on database systemctl start whitespace-staff-changes.timer
say "a change of staff reaches the operator once, also after an alert that did not arrive"
on database systemctl stop whitespace-orders.timer
# Whether a look at the mailbox, or at what $unit names, $1 minutes from now
# ends as $2 says, and the first and the second person have then been called $3
# and $4 times in all.
unit=orders
calls() {
  local ended=0 seen
  on database sh -c "systemctl reset-failed whitespace-$unit 2>/dev/null; systemctl set-environment NOW=$((began + $1 * 60)); systemctl start whitespace-$unit" 2>/dev/null || ended=1
  seen="$ended $(on box sh -c 'touch /alerts.first /alerts.second; echo $(wc -l </alerts.first) $(wc -l </alerts.second)')"
  [ "$seen" = "$2 $3 $4" ] || { echo "a look after $1 minutes: $seen, not $2 $3 $4" >&2; return 1; }
}
mail() { on box runuser -u example -- sh -c "$*"; }
began=$(date +%s)
calls 0 0 0 0
mail touch -d "@$began" /box/mail/cur/1:2,
calls 0 0 1 0
calls 9 0 1 0
calls 10 0 2 0
calls 19 0 2 0
calls 20 0 3 1
calls 39 0 3 1
calls 40 0 4 2
calls 59 0 4 2
calls 60 0 5 3
calls 119 0 5 3
calls 120 0 6 4
for person in first second; do on box tail -n 1 "/alerts.$person" | grep -qx 'database: mails to the address for authorities wait: 1, the oldest for 120 minutes, the newest for 120. An order about terrorist content leaves 60'; done
# Another mail has an hour of its own.
mail touch -d "@$((began + 125 * 60))" /box/mail/cur/2:2,
calls 125 0 7 4
mail mv /box/mail/cur/* /box/mail/.Done/cur
calls 300 0 7 4
say "a mail of an authority calls the first person at once and after 10 minutes, everybody after 20, 40 and 60 and every hour, until it is moved"
on box touch /deaf.first
mail touch -d "@$((began + 300 * 60))" /box/mail/cur/3:2,
calls 300 1 7 5
calls 301 1 7 5
on box rm /deaf.first
calls 302 0 8 5
on box systemctl stop dovecot.socket dovecot
calls 303 1 8 5
calls 310 1 9 5
calls 313 1 10 5
on box tail -n 1 /alerts.first | grep -q 'nobody can tell whether an authority wrote'
calls 330 1 11 6
watch database
on box grep -qx 'database: whitespace-orders failed or does not run' /alerts
on box systemctl start dovecot
mail mv /box/mail/cur/3:2, /box/mail/.Junk/cur
calls 330 0 11 6
seen database 'over: whitespace-orders failed or does not run' 1
fails on database /opt/whitespace/check.sh
on box grep -q 'lie in the folder Junk: 1. One can be an order' /alerts
mail rm /box/mail/.Junk/cur/3:2,
say "who cannot be called is passed over; a mailbox that is away calls the first person after ten minutes; spam is counted"
on database systemctl stop whitespace-cases.timer
moderation() { on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"SET search_path = moderation; $1"; }
moderation "UPDATE cases SET state = 'open';
INSERT INTO orders (order_id, kind, authority, country, cross_border, reference, legal_basis, received_at, deadline_at, territory, redress, staff, entered_at)
  SELECT case_id, 'terrorist', 'x', 'DE', false, 'x', 'x', $began, $began + 3600, 'x', 'x', case_id, $began + 720 FROM cases;
INSERT INTO ordered SELECT order_id, '{}', order_id FROM orders"
unit=cases
calls 13 0 11 6
calls 20 0 12 7
calls 40 0 13 8
on box tail -n 1 /alerts.second | grep -qx 'database: orders of authorities wait for a decision: 1, the oldest for 40 minutes, the newest for 40. An order about terrorist content leaves 60'
# One that no longer holds calls nobody.
moderation "UPDATE orders SET ended = 'withdrawn', ended_at = $began, ended_by = order_id"
calls 60 0 13 8
moderation "UPDATE cases SET state = 'closed'"
moderation "UPDATE orders SET ended = NULL, ended_at = NULL, ended_by = NULL"
calls 1452 0 13 8
told "${report/a day: 0/a day: 1}" 1
# No authority wrote it, so nobody waits for an answer.
moderation "UPDATE decisions SET not_followed = 'not_an_order'"
on database rm /var/lib/whitespace-cases/told
told "$report" 2
moderation "UPDATE decisions SET not_followed = NULL; UPDATE orders SET ended = 'withdrawn', ended_at = $began, ended_by = order_id"
on database rm /var/lib/whitespace-cases/told
told "$report" 3
# Data went out: an owner is asked every day from the end of the silence on.
moderation "INSERT INTO information_orders (order_id, authority, country, reference, legal_basis, received_at, redress, staff, entered_at, silent_until, answered_at, answered_by)
  SELECT order_id, 'x', 'DE', 'x', 'x', $began, 'x', staff, $began, $began + 90000, $began, staff FROM orders;
INSERT INTO information_given SELECT order_id, order_id, '{identity}', $began FROM orders"
on database rm /var/lib/whitespace-cases/told
told "$report" 4
calls 1512 0 13 8
told "${report%0}1" 1
on database sh -c 'systemctl unset-environment NOW; systemctl start whitespace-orders.timer whitespace-cases.timer'
say "an order that nobody decides calls from its entry on, and one without an answer is told after a day, unless it no longer holds"
waiting() { on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"UPDATE comments.comments SET position = NULL, published_at = NULL, received_at = received_at - 7200, $1"; }
watch database
waiting "state = 'waiting', failed_reviews = 1, review_after = 9999999999"
seen database 'a comment waits for its review for more than an hour' 1
waiting "state = 'unreviewable'"
seen database 'over: a comment waits for its review for more than an hour' 1
say "a comment that waits too long reaches the operator, and that it is over"
known() { on database runuser -u postgres -- psql -qv ON_ERROR_STOP=1 whitespace <<<"$1"; }
known "INSERT INTO media.known_images (content_id, state, since, fingerprints)
  VALUES (decode(repeat('00', 33), 'hex'), 'waiting', now() - interval '2 hours', decode(repeat('00', 32), 'hex'))"
seen database 'a picture waits for the list of known pictures for more than an hour' 0
on database sh -c 'echo WS_SHIELD_USER=x >>/etc/whitespace/site.env'
seen database 'a picture waits for the list of known pictures for more than an hour' 1
known "DELETE FROM media.known_images"
seen database 'over: a picture waits for the list of known pictures for more than an hour' 1
on database sed -i /^WS_SHIELD_USER=/d /etc/whitespace/site.env
say "a picture that waits too long for the list of known pictures does too, where a list is asked"
# The two rows alone, without the payment and the request they belong to.
known "SET session_replication_role = replica;
  INSERT INTO collaborations.objections (id, request, part, side, text, objected_at)
    VALUES (decode(repeat('00', 16), 'hex'), decode(repeat('00', 16), 'hex'), decode(repeat('00', 32), 'hex'),
      2, 'It names no studio.', extract(epoch FROM now()) - 11 * 86400);
  INSERT INTO payments.parts (payment, giver, request, part, commission_rate, expires_at, stage)
    SELECT gen_random_uuid(), gen_random_uuid(), request, part, 0, 0, 'objected' FROM collaborations.objections"
seen database 'an objection to a paid part waits for a decision for more than ten days' 1
known "UPDATE payments.parts SET stage = 'back'"
seen database 'over: an objection to a paid part waits for a decision for more than ten days' 1
known "SET session_replication_role = replica; DELETE FROM payments.parts; DELETE FROM collaborations.objections"
say "an objection that nobody decides reaches the operator"
node browser.mjs
say "both web apps work under their security headers, and the app posts a photo"
# The client offers a key for the classical group only and names ML-KEM second.
openssl s_client -connect "$HUB_IP:443" -servername hub.example.org -groups X25519:X25519MLKEM768 -brief </dev/null 2>&1 | grep -q 'group: X25519MLKEM768'
[ "$(on box curl -sk -o /dev/null -w '%{http_code}' --resolve "hub.example.org:443:$HUB_IP" https://hub.example.org/readyz)" = 404 ]
for closed in "$net.2/5432" "$HUB_IP/80"; do fails on box timeout 2 bash -c "</dev/tcp/$closed"; done
fails on hub runuser -u ws-worker -- cat /etc/whitespace/api.env
say "ML-KEM is preferred; the probes, the database, port 80 and the secrets are closed"

# One listener on the box at two addresses: its own on the private network,
# and one that stands for a server on the internet. No packet leaves for it.
# The names end in a dot, as the hub asks for them.
far=93.184.216.34
on box sh -c "ip addr add $far/32 dev lo; systemd-run -q python3 -m http.server 443"
on hub sh -c "ip route add $far via $net.4; printf '%s\\n' '$far far.example.net.' '$net.4 near.example.net.' >>/etc/hosts"
until on hub curl -s -o /dev/null "http://$net.4:443"; do sleep 0.2; done
opens() { on hub runuser -u "$1" -- timeout 5 bash -c "</dev/tcp/$2" 2>&1; }
opens ws-fetch "$far/443"
for inside in "$net.4/443" "$net.2/5432" 127.0.0.1/8080; do
  opens ws-api "$inside"
  # What the firewall's refusal reads like, and a closed port's does not.
  [[ $(opens ws-fetch "$inside") = *'No route to host'* ]]
done
[[ $(opens ws-fetch 127.0.0.53/53) = *'Connection refused'* ]]
# The whole way, asked as ws-api and ws-worker ask, until the far server speaks no TLS.
fetched() {
  on hub runuser -u "$1" -- python3 - "$2" <<'EOF'
import json, socket, struct, sys
ask = json.dumps({"Fetch": {"name": sys.argv[1], "method": "GET", "target": "/", "headers": [], "max_body": 9, "time_ms": 9000}}).encode()
hub = socket.socket(socket.AF_UNIX)
hub.connect("/run/ws-fetch.sock")
hub.sendall(struct.pack(">I", len(ask)) + ask + bytes(4))
answer = hub.makefile("rb")
print(json.loads(answer.read(*struct.unpack(">I", answer.read(4))))["Err"])
EOF
}
for process in api worker; do
  [ "$(fetched "ws-$process" far.example.net)" = Tls ]
  [ "$(fetched "ws-$process" near.example.net)" = AddressNotGlobal ]
  on hub systemctl show -P Environment "ws@$process" | grep -q WS_FETCH_SOCKET=/run/ws-fetch.sock
done
say "a fetch reaches a server outside; the system refuses it the private network, the database and the hub itself"

on hub systemctl stop ws@api
node client.mjs check anna ben & reader=$!
while kill -0 "$reader" && ! on hub ss -tnH state established '( sport = :443 )' | grep -q .; do sleep 0.1; done
on hub systemctl restart ws@api ws@worker
wait "$reader"
say "a restart is a wait, not an error"

first=$(on hub cat /opt/whitespace/current/VERSION)
../keys.sh certify "$keys" >/dev/null
../keys.sh web-push "$keys"
for _ in 1 2; do cat "$keys/secrets/franking.key" >>"$keys/secrets/franking.retired"; openssl rand -hex 32 >"$keys/secrets/franking.key"; done
(cat "$work/site.env" && printf '%s\n' WS_OPEN_VOICES=on WS_OPEN_PROJECTS=on WS_OPEN_PAID_WORK=on) >"$work/leak.env"
fails ../keys.sh pack "$keys" "$work/leak.env"
echo WS_OPEN_VOICES=on >>"$work/site.env"
../keys.sh pack "$keys" "$work/site.env"
grep -qE '^WS_HUB_RETIRED_FRANKING_KEYS=([0-9a-f]{64},)+[0-9a-f]{64}$' "$keys/hub/api.env"
docker cp -q "$keys/hub/." whitespace-prove-hub:/etc/whitespace
on hub sh -c 'cp -r /root/whitespace-* /root/next && cd /root/next && echo next >VERSION && sed -i "\| ./VERSION|d" SHA256SUMS && sha256sum ./VERSION >>SHA256SUMS && deploy/setup.sh hub worker' >"$work/hub.log" 2>&1
[ "$(on hub readlink /opt/whitespace/current)" = /opt/whitespace/releases/next ]
# The new worker met the row of the hub before, which had opened nothing.
[ "$(grep -c '"voices":true' "$work/hub.log")" = 2 ]
node client.mjs check anna ben
print=$(printf 'AB:%.0s' {1..31})AB
# Long enough that Caddy would compress it.
certs=$print,$print,$print,$print,$print
printf '%s\n' WS_APPLE_PUSH_TEAM_ID=TEAM123456 WS_APPLE_PUSH_TOPIC=org.example.app ANDROID_PACKAGE=org.example.app |
  on hub sh -c 'cat >>/etc/whitespace/site.env'
back() { on hub "/opt/whitespace/releases/$first/deploy/setup.sh" hub worker >"$work/hub.log" 2>&1; }
fails back
grep -q '^setup.sh: ANDROID_CERTS in site.env is missing' "$work/hub.log"
on hub sh -c "echo ANDROID_CERTS=$certs >>/etc/whitespace/site.env"
# Passkeys belong to the host the app was built for, and pages below it could ask for them.
for wrong in APP_HOST=elsewhere.example.org ADMIN_HOST=admin.app.example.org; do
  on hub sh -c "cp /etc/whitespace/site.env /root/site.env; echo $wrong >>/etc/whitespace/site.env"
  fails back
  grep -qE '^setup.sh: (the web app in this release was not built for https://elsewhere|admin.app.example.org lies below APP_HOST)' "$work/hub.log"
  on hub cp /root/site.env /etc/whitespace/site.env
done
back
diff - <(links) <<EOF
{"applinks":{"details":[{"appIDs":["TEAM123456.org.example.app"],"components":[{"/":"/u/*"},{"/":"/post-comments/*"},{"/":"/organisation-page/*"},{"/":"/project-page/*"},{"/":"/account-stories/*"}]}]},"webcredentials":{"apps":["TEAM123456.org.example.app"]}}
200 application/json
[{"relation":["delegate_permission/common.handle_all_urls","delegate_permission/common.get_login_creds"],"target":{"namespace":"android_app","package_name":"org.example.app","sha256_cert_fingerprints":["${certs//,/\",\"}"]}}]
200 application/json
EOF
[ "$(on hub readlink /opt/whitespace/current)" = "/opt/whitespace/releases/$first" ]
node client.mjs check anna ben
web_push true
say "an update with renewed certificates and a key for web push, the way back, the files that open links and let the apps use passkeys, and two hosts that are refused"

on hub systemctl start whitespace-files-backup
node client.mjs delete ben
on hub /opt/whitespace/check.sh
on database /opt/whitespace/check.sh
for server in hub database; do watch "$server"; on "$server" test ! -s /var/lib/whitespace-watch/told; done
say "nothing failed, nothing overdue; the backup of the files still holds ben's photo"

alerts() { on "$1" /opt/whitespace/check.sh >/dev/null || true; on box grep -q "$2" /alerts; }
on hub sh -c 'cd /srv/whitespace && mv files kept && install -d -o ws-api files'
fails on hub systemctl start whitespace-files-backup
seen hub 'whitespace-files-backup failed or does not run' 1
on hub sh -c 'cd /srv/whitespace && rmdir files && mv kept files; sed -i "s/^DATABASE_URL=/NO_&/" /etc/whitespace/worker.env; systemctl restart ws@worker || true'
until [ "$(on hub systemctl show -P NRestarts ws@worker)" -gt 1 ]; do sleep 0.2; done
on hub sh -c 'umount -l /srv/whitespace; echo "/dev/gone /srv/whitespace ext4 nofail 0 2" >>/etc/fstab'
seen hub 'ws@worker failed or does not run' 1
alerts hub 'hub: the volume is not mounted'
on database systemctl stop postgresql@19-main
on database sh -c 'sed -i /^DISK_WARN/d /etc/whitespace/site.env; mount -t tmpfs -o size=1M full /srv/whitespace && head -c 900K /dev/zero >/srv/whitespace/file'
alerts database 'database: an unknown number of background steps'
on box grep -q 'database: /srv/whitespace is 8. percent full' /alerts
say "an empty store is not backed up; it, a service in a loop, a volume that is full or gone and an unreadable count reach the operator"

docker rm -fv whitespace-prove-{database,hub} >/dev/null
both 1
node client.mjs check anna --gone ben
# Anna's photo and the one the app posted.
[ "$(on hub sh -c 'ls /srv/whitespace/files/objects | wc -l')" = 2 ]
fails on hub sh -c 'ls -d /srv/whitespace/*.replaced-*'
fails on database sh -c 'ls -d /srv/whitespace/*.replaced-*'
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

watch database
# Caddy holds a request for 20 seconds before it gives up, which the restart
# above needed. Four requests would wait that long here.
on hub sh -c 'sed -i "s/lb_try_duration 20s/lb_try_duration 1s/" /etc/caddy/Caddyfile && grep -q "lb_try_duration 1s" /etc/caddy/Caddyfile && systemctl reload caddy'
on hub systemctl stop ws@api
[ "$(code)" = 502 ]
seen database 'https://hub.example.org does not answer' 1
seen database 'https://hub.example.org does not answer' 0
on hub systemctl start ws@api
until on hub curl -sf http://127.0.0.1:8080/readyz >/dev/null; do sleep 1; done
seen database 'over: https://hub.example.org does not answer' 1
say "a hub that does not answer reaches the operator once from the other server, and once when it is over"

# Until here nobody rented a server that converts, as everybody starts.
node client.mjs film posted
node client.mjs versions posted 1920x1080
renditions() { on database runuser -u postgres -- psql -qAtv ON_ERROR_STOP=1 whitespace -c "$1"; }
for _ in $(seq 60); do
  avif=$(renditions "SELECT count(*) FROM media.manifest_objects WHERE role = 2 AND media_type = 4")
  [ "$avif" != 2 ] || break
  sleep 1
done
[ "$avif" = 2 ]
say "the poster of the video has its two smaller versions as AVIF, from a process without a network"
# A byte of brightness for each pixel, and two of colour for each four.
pixels=$(on hub perl -MIO::Socket::UNIX -e 'my $s = IO::Socket::UNIX->new(shift) or die; local $/; print $s <STDIN>; shutdown $s, 1; print length <$s>' /run/ws-avif-decoder.sock <../../crates/ws-imaging/tests/fixtures/still-720x108.obu)
[ "$pixels" = $((720 * 108 * 3 / 2)) ]
say "a photo that comes as AVIF is decoded, in a process like that"
echo "WS_TRANSCODER_URLS=http://$net.5:8090" >>"$work/site.env"
../keys.sh pack "$keys" "$work/site.env"
# The files of a job need a file system of the kind a server has.
server transcoder 5 -v /var/tmp
setup transcoder "" transcoder
docker cp -q "$keys/database/." whitespace-prove-database:/etc/whitespace
setup hub "" hub worker
say "a video is posted and plays without a server that converts, and one is added"
for inside in "$net.2/5432" "$HUB_IP/443"; do
  [[ $(on transcoder timeout 5 bash -c "</dev/tcp/$inside" 2>&1) = *'No route to host'* ]]
done
on hub timeout 2 bash -c "</dev/tcp/$net.5/8090"
fails on box timeout 2 bash -c "</dev/tcp/$net.5/8090"
# Waits until no server took a video that the hub wants to convert.
put_off() { for _ in $(seq 60); do [ "$(renditions "SELECT min(postponed) > 0 FROM media.renditions WHERE state = 'working'")" != t ] || return 0; sleep 1; done; return 1; }
# ws-transcode takes no job unless it is process 1 of a namespace. Whether this
# machine lets a container have one is asked without its unit, whose own faults
# must fail the run.
apart=$(on transcoder systemd-run -q --wait --pipe -p PrivatePIDs=yes readlink /proc/self || true)
if [ "$apart" = 1 ]; then
  node client.mjs versions posted 1920x1080 1280x720 854x480 640x360
  on transcoder timeout 20 sh -c 'while systemctl list-units --plain --no-legend "ws-transcode@*" | grep -q .; do sleep 0.2; done'
  fails on transcoder sh -c 'cat /proc/[0-9]*/comm | grep -E "ffmpeg|ws-transcode"'
  left=$(on transcoder find /tmp /var/tmp /dev/shm -type f)
  [ -z "$left" ]
  say "it gets three smaller versions; the server that made them opens no connection to the private network, takes jobs from the hub alone and keeps nothing"
else
  unchecked="NOT CHECKED: PrivatePIDs, the wall between two conversions, and every conversion behind it. The probe failed, so this machine may give a container no namespace of processes"
  # In CI a missing check must not look like a passed one.
  if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::error::$unchecked"; exit 1; fi
  echo "$unchecked"
  put_off
  say "a server without that wall takes no job"
fi
on transcoder systemctl stop ws-transcode.socket
node client.mjs film large
node client.mjs versions large 1280x720
put_off
# As after an hour.
renditions "UPDATE media.renditions SET postponed = 10 WHERE state = 'working'"
seen database 'a video waits for its smaller versions for more than an hour' 1
seen database 'a video waits for its smaller versions for more than an hour' 0
on transcoder systemctl start ws-transcode.socket
if [ "$apart" = 1 ]; then
  renditions "UPDATE media.renditions SET free_at = now() WHERE state = 'working'"
  node client.mjs versions large 1280x720 854x480 640x360
  seen database 'over: a video waits for its smaller versions for more than an hour' 1
fi
say "while that server is away a video plays as posted, and the operator hears of it once"
# Until here the admin app shows no servers, as everybody starts.
echo OPS_HOST=ops.example.org >>"$work/site.env"
fails ../keys.sh pack "$keys" "$work/site.env"
echo made-up-token >"$keys/secrets/hetzner.token"
../keys.sh pack "$keys" "$work/site.env"
fails grep -rF -e made-up-token -e ws_ops "$keys"/hub/{api,worker}.env "$keys/transcoder"
# The provider is away: no request of this run leaves for it.
on hub sh -c 'echo 127.0.0.1 api.hetzner.cloud >>/etc/hosts'
fails setup hub "" hub worker 2>/dev/null
grep -q 'ws-ops does not start' "$work/hub.log"
setup database "" database
setup hub "" hub worker
grep -q 'nobody can tell whether the token for ws-ops may only read' "$work/hub.log"
member=$(printf 'aa%.0s' {1..16})
read -r key public < <(node client.mjs staff-key)
staff_log "INSERT INTO staff.keys VALUES ('\x$key', '\x$member', '\x$public', 0)"
[ "$(node client.mjs ops "$member")" = provider_unavailable ]
[ "$(node client.mjs ops "${member//a/b}")" = not_staff ]
[ "$(node client.mjs programs "$member")" = "$(printf "%s hub $first runs\n" ws-api ws-ops ws-worker)" ]
as_ops() { on database runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<<"SET ROLE ws_ops; $1"; }
as_ops "SELECT staff FROM staff.members" | grep -q "$member"
for closed in identity.accounts staff.log; do fails as_ops "SELECT FROM $closed"; done
for other in ws-api ws-ops; do fails on hub runuser -u "$other" -- cat /etc/whitespace/hetzner.token; done
seen hub 'ws@ops failed or does not run' 0
say "ws-ops takes a signed request of staff up to the provider, says which program runs in which version, and reads no account; its token is closed to the hub"
fails on hub sh -c "journalctl -u caddy | grep -F $net.1"
for server in hub database; do
  on "$server" journalctl --no-pager -o cat >"$work/journal"
  for secret in "$keys"/secrets/*.{seed,key,retired,password,token}; do fails grep -qFf "$secret" "$work/journal"; done
  # Caddy prints its environment.
  fails grep -q ^ALERT_URL= "$work/journal"
done
say "no secret in a journal, no visitor's address in the proxy's"
rm "$keys/secrets/hetzner.token"
sed -i /^OPS_HOST/d "$work/site.env"
../keys.sh pack "$keys" "$work/site.env"
setup database "" database
setup hub "" hub worker
fails on hub systemctl is-active ws@ops
[ "$(on database runuser -u postgres -- psql -qAt whitespace <<<"SELECT rolcanlogin FROM pg_roles WHERE rolname = 'ws_ops'")" = f ]
say "without its token ws-ops and its login are off again"
