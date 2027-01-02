# From an empty account to a running hub

This page takes one person from an empty Hetzner Cloud project to an owner signed in to the admin app. Every step is a command. [infra/README.md](../infra/README.md) says why the servers look as they do, and the files in [deploy](../deploy) do the work: the same scripts install, update and restore. `deploy/prove/run.sh` runs them against containers, on your machine and in CI.

## What you get

| Server | Runs | Holds |
| --- | --- | --- |
| hub | Caddy on port 443, `ws-api` on 127.0.0.1, `ws-worker`, `ws-ops` once you add its token, `ws-fetch` for the moment of a fetch, and `aomenc` or `aomdec` for the moment in which it encodes or decodes a photo | The photos, on a volume. The hub's working keys |
| database | Postgres 19 on its private address | Everything else, on a volume |
| transcoder, once you rent one | `ws-transcode` and ffmpeg, for the moment of a conversion | Nothing |
| Storage Box, in another location | Nothing of ours | The backups, encrypted before they arrive |

You need:

- a Hetzner Cloud project, and a domain whose DNS you control. This page uses `example.org`;
- an **offline machine** with Linux on x86-64 and an encrypted disk. It holds every secret, and it never goes online;
- the operator's **legal texts**, checked by a lawyer: [What the operator must write](legal-texts.md);
- a **build machine** with Linux on x86-64, a checkout of this repository, Rust, Node 24, pnpm, gcc, make and OpenTofu (versions in [CONTRIBUTING.md](../CONTRIBUTING.md) and `infra/versions.tf`). Its C library must be no newer than the servers': Ubuntu 26.04 or 24.04 will do;
- an address that takes a `POST` with a line of text and shows it to you, such as a webhook of your chat. The servers send it what is overdue, that a case waits for a moderator, that an authority waits for an answer and that staff was changed: the host's name and one sentence, never a person's data, only the staff ids of the people who run the hub. It need not wake anybody;
- a **mailbox for authorities** that nothing else uses, at a mail provider that offers IMAP, and for each person on call an address of the same kind that makes a phone ring at night: an order to remove terrorist content leaves one hour. "The mailbox for authorities" below sets both up.

Commands start with the machine they run on in a comment.

## 1. Make the keys, offline

```sh
# build machine
cargo build --release --locked -p ws-rootkey
mkdir -p /media/stick/tools/bin
cp -r deploy /media/stick/tools/
cp target/release/ws-rootkey /media/stick/tools/bin/
```

```sh
# offline machine
cp -r /media/stick/tools ~/whitespace-tools
chmod -R u+x ~/whitespace-tools
~/whitespace-tools/deploy/keys.sh new ~/whitespace-keys
~/whitespace-tools/deploy/keys.sh certify ~/whitespace-keys
cp ~/whitespace-keys/root/root.public ~/whitespace-keys/secrets/*.ssh.pub /media/stick/
```

`~/whitespace-keys` now holds the root key, the seeds of the working keys, the franking key, the key of web push, the key of the email addresses and the passwords of the database and of the backups. Copy the folder to a second encrypted disk and keep that one in another place. Without the two backup passwords in it, nobody can read a backup.

## 2. Make the servers

Decide first where OpenTofu's state lives ([infra/README.md](../infra/README.md), "Where the state lives"). It holds the Storage Box's password, so keep it as you keep a secret.

```sh
# build machine
umask 077
cat > ~/whitespace.tfvars <<EOF
ssh_public_keys = ["$(cat ~/.ssh/id_ed25519.pub)"]
ssh_allowed_ips = ["192.0.2.10/32"]
backup = { ssh_public_keys = ["$(cat /media/stick/hub.ssh.pub)", "$(cat /media/stick/database.ssh.pub)"] }
backup_password = "$(openssl rand -base64 30)Aa1!"
EOF
# the token, see below
read -rs HCLOUD_TOKEN && export HCLOUD_TOKEN
tofu -chdir=infra init
tofu -chdir=infra apply -var-file="$HOME/whitespace.tfvars"
tofu -chdir=infra output
```

**The token lives for one change.** Make it in the provider's console, in the project under "Security" and "API tokens", with "Read & Write". When `apply` is done, delete it there and run `unset HCLOUD_TOKEN`. Make a new one for each later change: whoever has such a token can read and delete every server, every volume and with them all data.

`192.0.2.10` stands for the address you work from. If two people run the servers, name both keys and both addresses now, with a comma between them. Keep `~/whitespace.tfvars` beside the state, and as secret: it holds the Storage Box's password, and every later `apply` needs the file.

## 3. Point the names at the hub

In your DNS, give `hub.example.org`, `app.example.org` and `admin.example.org` an A record with the hub's `ipv4` of the output and an AAAA record with its `ipv6`. Caddy asks Let's Encrypt for the certificates over port 443 at its first start, so wait until this answers with that address:

```sh
# build machine
dig +short hub.example.org app.example.org admin.example.org
```

**Choose the app's name for good.** Passkeys belong to it ([decision 0016](decisions/0016-sign-in.md)), and each of them opens nothing under another name. For Whitespace it is `app.whitespace.ink`, and it never changes. **Put no other host below it**, the admin app least of all: a page on `admin.app.example.org` could ask for the passkeys of `app.example.org`. `setup.sh` refuses such a name. Beside it, as above, is right.

## 4. Pack the release

```sh
# build machine, in a clean checkout of the commit you want to run
pnpm install --frozen-lockfile
mkdir -p ~/releases
deploy/release.sh https://hub.example.org https://app.example.org /media/stick/root.public ~/releases
```

The web apps carry the hub's address and root key, and the app its own address, so an archive serves this hub alone. `setup.sh hub` stops if the app was built for another address than `APP_HOST`: its passkeys would belong to a host where it does not run. It holds the hub's programs, the two apps, the scripts of `deploy`, the public root key, Whitespace's licence and, in `NOTICES.txt`, the licence texts of the free software in the programs. Each script, page, font and WebAssembly module of the apps lies there twice, the second time packed with Brotli (`deploy/compress.mjs`), and Caddy sends that one. So never change a file of an app on the server: a browser would still get the packed one.

It also holds ffmpeg, which converts videos, under a licence of its own (`ffmpeg-licence.txt`). `deploy/ffmpeg.sh` builds it from the sources it names and keeps it in `target/ffmpeg`, so a release waits for it only when the script or the compiler changed, about two minutes. Its sources lie beside the archive in `whitespace-<version>-ffmpeg-source.tar`. The servers do not need that file. Keep it with the archive: whoever gives the archive to somebody else gives them this file too.

If you changed Whitespace, run `export EXPO_PUBLIC_SOURCE_URL=<address of your source>` before you pack. The page "Free software" of both apps names the packed version and links to that address, by default the repository of Whitespace. Section 13 of the AGPL asks you to offer your users the source of the version you run.

## 5. Fill in the site file

```sh
# build machine
cp deploy/site.example.env /media/stick/site.env
"${EDITOR:-nano}" /media/stick/site.env
ssh-keyscan -p 23 "$(tofu -chdir=infra output -json backup | jq -r .host)" > /media/stick/backup.known_hosts
ssh-keygen -lf /media/stick/backup.known_hosts
```

The comments of the file say what each line takes. Compare the fingerprints with the ones Hetzner publishes for Storage Boxes.

Put the five legal texts into `/media/stick/legal-texts`: [What the operator must write](legal-texts.md) gives their names, their form and what they have to say. The hub does not start without them. Then carry the stick to the offline machine:

```sh
# offline machine
cp -r /media/stick/{site.env,backup.known_hosts,legal-texts} ~/whitespace-keys/
~/whitespace-tools/deploy/keys.sh pack ~/whitespace-keys ~/whitespace-keys/site.env
cp -r ~/whitespace-keys/{hub,database} /media/stick/
```

`pack` prints a line for each part that stays off: "Pushes and the comment reviewer" below says what a person then misses.

`hub` and `database` on the stick hold secrets. Every step that carries them to a server deletes them from the stick, but a deleted file can be read back: use the stick for nothing else and lock it away.

### Pushes and the comment reviewer

The hub opens without these, and you can add each one later. What is no secret goes into the site file. A secret is a file in `~/whitespace-keys/secrets` on the offline machine, under the name below, and `pack` refuses a site file that holds one.

| Part | File in `secrets` | In the site file | Without it |
| --- | --- | --- | --- |
| Web push | `web-push.key`, which `keys.sh new` makes | `WS_WEB_PUSH_CONTACT` | The hub wakes no browser, and no Android phone through a distributor. Whoever has the app closed learns of a stranger's sign-in only when they open it |
| Pushes to iPhones | `apple.p8`, the key file as Apple gives it out | `WS_APPLE_PUSH_KEY_ID`, `WS_APPLE_PUSH_TEAM_ID`, `WS_APPLE_PUSH_TOPIC` | The same on an iPhone |
| Pushes to Android phones | `google.json`, the key file as Google gives it out | Nothing | The same on an Android phone |
| [List of known pictures of child abuse](#a-list-of-known-pictures-of-child-abuse) | `shield.password` | `WS_SHIELD_USER` | Nobody asks whether a picture is a known one. Moderators learn of it from a report alone |
| [The servers in the admin app](#the-servers-in-the-admin-app) | `hetzner.token`, which may only read | `OPS_HOST` | The Infrastructure section says that it is not connected. The provider's console shows the same |
| [Emails](#emails) | `mail.password` | `WS_MAIL_HOST`, `WS_MAIL_USER`, `WS_MAIL_FROM` | The hub writes no email to anybody |
| Comment reviewer | `reviewer.token`, if the model server asks for one | `WS_REVIEWER_URL`, `WS_REVIEWER_MODEL` | **Every comment waits, and nobody but its writer sees it** |

[`ws-phone-push`](../crates/ws-phone-push/README.md) says step by step where Apple and Google give out the files and the ids. Which model reviews comments, and on which server, is not decided yet, so on a new hub comments wait. The worker sends their text to `WS_REVIEWER_URL` unencrypted: the model server belongs on the private network.

A `~/whitespace-keys` made before `keys.sh new` made a key for web push gets one with one command, once `~/whitespace-tools` is copied anew as in step 1:

```sh
# offline machine
~/whitespace-tools/deploy/keys.sh web-push ~/whitespace-keys
```

### Emails

With these settings the app asks for an address after the sign-up and on the account page. It brings notices and, unless the person switches that off, a way back into the account that takes 14 days. [Decision 0016](decisions/0016-sign-in.md#7-the-email-address) says which emails the hub writes.

The hub hands its emails to one mail provider, which delivers them. The provider reads each address and each text, so you need a contract with it on processing personal data, and the [privacy statement](legal-texts.md#privacy-statement) names it.

1. Take a provider that lets a program sign in with a name and a password and takes `STARTTLS` on port 587 or 2525. Hetzner blocks ports 25 and 465 on new servers, and the hub refuses both.
2. Choose the address the emails come from, such as `hub@example.org`, and set the records `SPF`, `DKIM` and `DMARC` of its domain as the provider says. Without them many mailboxes put the emails into spam or refuse them.
3. Switch off everything with which the provider counts who opens a mail or follows a link. It would put a picture into the mail or change the text.
4. Mails that cannot be delivered come back to that address, and each names a person's address. Let its mailbox delete what is older than a week. Ask the provider how long its own logs name addresses.
5. Write the password into `~/whitespace-keys/secrets/mail.password` on the offline machine, on one line, and `WS_MAIL_HOST`, `WS_MAIL_USER` and `WS_MAIL_FROM` into the site file, with `WS_MAIL_PORT` if it is not 587. Then `pack` and copy as for a renewal, without `certify`.

**The key `email.key`** seals the addresses in the database, and `keys.sh new` makes it. A folder from before that gets one with `keys.sh email`, once. Never make a second one: every address under the first is lost, and the people behind them hear of nothing any more. Keep it with the other keys and never beside a backup of the database. The backups on the Storage Box hold the sealed addresses alone. Whoever has such a backup and this key reads them all.

**`WS_MAIL_PER_DAY`** is the most codes in a day, 1000 without the setting. Raise it when `check.sh` says that emails were held back and people asked for the codes, not one flood of strangers. Notices, such as the one about a new device, do not count.

`keys.sh` writes `WS_MAIL_APP_URL` from `APP_HOST`, for the link with which each mail about a way back can stop it.

`journalctl -u ws@worker -o cat | grep emails` on the hub shows whether it is on. The worker does not start with a part of the settings.

### A list of known pictures of child abuse

Off until you have an access to [Shield](https://projectarachnid.com/en/) and add it: [decision 0010](decisions/0010-known-images.md) says what you ask Shield and the lawyer before, and what you add to the [privacy statement](legal-texts.md#privacy-statement). Write the password into `secrets/shield.password`, on one line, and the user name into the site file as `WS_SHIELD_USER`, then `pack` and copy as for a renewal, to both servers.

From that start on the hub asks Shield about each picture that somebody uploads, and **it never looks at the pictures that are already published**. It sends fingerprints and no picture. A match hides the post, the story or the picture of a page, and its case calls the people on call until somebody decides it, so set up [the calls](#the-mailbox-for-authorities) first. The hub's own storage gives a matched picture to nobody, wherever it stands. The case of a post or a story opens at once, that of the picture of a page within five minutes. A picture that was uploaded and never published gets none.

`journalctl -u ws@api -o cat | grep Shield` on the hub shows that it is on. Then publish a photo and look into the same log: a warning that the list did not answer says why. When a picture waits for an answer for more than an hour, the database server tells you. Its post shows meanwhile. If the line stays although Shield answers, it has no answer for that one picture: look at the post yourself.

After each change here, copy `~/whitespace-keys` to the second disk again, or a later `pack` from that copy switches the part off. Then run `pack` and the commands after it as for a renewal, without `certify`. For the comment reviewer, carry `database` to its server in the same way too: that server tells you of a comment that waits, and only if its own site file names the reviewer.

### Payments

**Not for a hub with people on it yet.** [Decision 0006](decisions/0006-money.md) lists what a test account has to show first, and what the lawyer and the tax adviser have to answer before a live one. A hub without the key takes no payments and shows no way to give any. With a test key everybody on the hub sees the way to give, and no money moves.

A key opens one gift at a time to a person, and nothing else. Support to organisations, support to projects, monthly support, goals, support to the platform itself and public lists of supporters each wait for an answer of their own in decision 0006. `WS_PAYMENTS_ALSO` in the site file opens those it names, such as `projects,monthly`.

1. Set the Stripe account up as [`crates/ws-stripe`](../crates/ws-stripe/README.md) says, with both webhook endpoints at `https://<HUB_HOST>/payments/webhook`.
2. Write the key into `~/whitespace-keys/secrets/stripe.key` on the offline machine, and the signing secrets of both endpoints into `stripe.webhooks` beside it, one on each line. To change a secret without losing an event, add the new one as a line of its own, and take the old one out once Stripe no longer signs with it.
3. Put `support.en.md`, `support.de.md` or both into the legal texts. Neither process starts with a key and without this text.
4. Run `pack` and the commands after it as for a renewal, without `certify`.

A live key works only with `WS_STRIPE_LIVE=on` in the site file. The limits have defaults, see `WS_PAYMENTS_` in the table of settings in the README.

### Photos on people's own computers

A person can keep the photos, videos and recordings they publish on a computer of their own, which runs `ws-node` ([decision 0005](decisions/0005-connect-a-node.md)). Two switches open this: `WS_API_STORAGE_NODES` for the hub, and `EXPO_PUBLIC_OWN_COMPUTER` for the build of an app, which shows the way to connect one. Both are off.

Before you open it:

- Hosted storage runs, as after the steps above. The hub keeps the previews there, and photos of everybody else. A video or a recording for somebody's computer lies there for up to six hours, until the hub sent it on.
- Videos there need the smaller versions of the next section. Without that service the hub takes photos and sound for such a computer, and the app says so. You pay for the conversion and for what the hub sends to the computers.
- `systemctl is-active ws-fetch.socket` on the hub says `active`. The hub reaches people's computers through it, and the distributors that wake Android phones without Google.
- Decide about `WS_API_MEDIA_RELAY`. With `on`, viewers get these photos, videos and sounds through your server and you pay for the traffic. With `off`, the app asks each viewer before it loads from somebody's computer, which then sees their network address.
- With the relay on, leave the hub 750 MiB of memory for it, half for photos and half for videos and sounds. In one measurement 63 slow viewers, each with a piece of 3.8 MiB of a video at 5.3 Mbit/s, filled the half for videos, and the hub took up to 369 MiB more than after its start. The 64th was told to try again shortly. Once all were done, the hub still held 138 MiB. 64 viewers of the same piece took 83 MiB. The hub was a debug build that fetched in its own process. A piece of a smaller version takes less, so more people can watch at once.
- Your terms and your privacy text say that people can do this, and what whoever runs such a computer has to do. That is question 2 of the decision, for your lawyer.

Open it in this order:

1. **The hub.** Write `WS_API_STORAGE_NODES=on` into the site file, and run `pack` and the commands after it as for a renewal, without `certify`.
2. **The web app.** Run `export EXPO_PUBLIC_OWN_COMPUTER=open` before `deploy/release.sh`, then update as usual.
3. **The phone apps.** Set the same before `apps/mobile/scripts/release.sh`.

The other order loses no photo either: a hub that is off refuses every new computer, the app says so, and photos go to your storage as before.

To close it, take the line out of the site file and leave the apps as they are. New photos then go to your storage. The photos on computers stay, the hub goes on renewing their leases, and viewers go on seeing them. Do not build an app without the switch while anybody has a computer connected: that screen is where people give the computer a new address, and a computer the hub no longer finds loses its photos within seven days. Tell the people with a computer before you close it, since their app goes on saying that new photos go there.

### Smaller versions of videos

A video plays as it was uploaded, and on a slow line it stops again and again. A server of its own makes smaller versions ([decision 0008](decisions/0008-transcoding-service.md)). `infra/` declares it and rents none: rent one when that is worth its price to you.

Set the server up after the two others:

1. Write `transcoder = { size = 1 }` into `~/whitespace.tfvars` and apply. `tofu -chdir=infra output pool_servers` names its addresses.
2. Write `WS_TRANSCODER_URLS=http://<its private address>:8090` into the site file, delete `~/whitespace-tools`, copy it anew as in step 1 and run `pack`. It makes a third folder, `transcoder`, with the site file and no secret.
3. Carry the folder and the release to the server as in step 6, and run `setup.sh transcoder` there. The server takes connections to port 8090 from `APP_IPS` alone, SSH as the others do, and opens none to the private network.
4. Carry `database` and `hub` over in the same way and run `setup.sh hub worker` again. The database server needs no more than the new site file: it tells you of a video that waits. The hub then converts the videos it has, the newest first.

A lost server is set up anew: it holds nothing. Without it, videos play as before, and those that wait are converted once it is back.

### The servers in the admin app

`ws-ops` lists the project's servers with their load and its volumes for owners and operators, and changes none ([decision 0013](decisions/0013-operating-from-the-admin-app.md)). Add it once the first owner is enrolled:

1. In the console, make an API token with **"Read"**. Write it into `~/whitespace-keys/secrets/hetzner.token` on the offline machine. `setup.sh` stops if the provider lets this token write.
2. Give `ops.example.org` the same DNS records as the hub, and write `OPS_HOST=ops.example.org` into the site file.
3. Pack a release whose admin app knows the address, and do so for every later one:

   ```sh
   # build machine
   export EXPO_PUBLIC_OPS_URL=https://ops.example.org
   deploy/release.sh https://hub.example.org https://app.example.org /media/stick/root.public ~/releases
   ```

4. Delete `~/whitespace-tools`, copy it anew as in step 1 and run `pack`. Carry `database`, `hub` and the release over as in step 6, and run `setup.sh database` first: it makes the login. Then run `setup.sh hub worker`.

To take it away, delete the token in the console and its file, take `OPS_HOST` out of the site file, and repeat the last step.

### The mailbox for authorities

Every minute the database server looks into the inbox of this mailbox, and calls the people on call while a mail lies there ([decision 0009](decisions/0009-orders-of-authorities.md)). It asks for the number and the time of arrival of each mail, never for a sender or a word.

| After the mail arrived | Who is called |
| --- | --- |
| Within a minute, and after 10 minutes | The first person |
| After 20, 40 and 60 minutes, then every hour | Everybody |

**Whoever takes care of a mail moves it to another folder. That ends its calls, for everybody.** A mail that is only read goes on calling.

Once somebody entered the order in the admin app, the same calls go on for the order, from the next one in the table and up to four minutes later, until a moderator has decided all its cases. They too count from the arrival of the mail, as the moderator entered it. So whoever entered an order can move its mail at once.

If the first person cannot be reached, the next one is called at once. If the mailbox does not answer for ten minutes, the first person is called once, and `ALERT_URL` hears of it too.

1. Make the mailbox, such as `orders@example.org`, with a password that opens nothing else. Name it in the contact text and nowhere else, and report it: [Contact points](legal-texts.md#contact-points).
2. Agree on one to five people and their order. Each needs the mailbox and the admin app at hand at night, with a staff key that may moderate, and an address that takes a `POST` with a line of text and rings the phone even when it is silent. The line holds numbers and no word of a mail.
3. Fill in `ORDERS_MAILBOX`, `ORDERS_SPAM`, `ORDERS_USER` and `WAKE_URLS` in the site file, and put the password beside the keys:

   ```sh
   # offline machine
   (umask 077; read -rsp "password of the mailbox: " word; printf '%s' "$word" > ~/whitespace-keys/secrets/orders.password)
   ```

4. Run `pack`, carry `database` to its server as in step 6 and run `setup.sh database`. For a later change of the list alone, the new site file is enough.

Copy `~/whitespace-keys` to the second disk again. `check.sh` counts once a day what arrived in the spam folder `ORDERS_SPAM`: look there, since an order can be among it.

**One person cannot promise the hour.** They sleep, fly or fall ill. Two who are not away at the same time can hold it nearly always.

## 6. Set up both servers

```sh
# build machine
for server in database hub; do
  read -rp "address of the $server server: " address
  rsync -a --chown=root:root --chmod=D711,F600 "/media/stick/$server/" "root@$address:/etc/whitespace/" && rm -r "/media/stick/$server"
  rsync ~/releases/whitespace-*.tar.gz "root@$address:"
done
ssh root@<database> 'tar xzf whitespace-*.tar.gz && whitespace-*/deploy/setup.sh database'
ssh root@<hub> 'tar xzf whitespace-*.tar.gz && whitespace-*/deploy/setup.sh hub worker'
curl -s https://hub.example.org/openapi.json | head -c 100
```

`setup.sh` formats a volume only if every byte of it is zero, and reads all of it to know, which takes a few minutes the first time. `setup.sh database` ends with a first backup. `setup.sh hub worker` ends once the hub answers and its files are backed up, and prints what each of the two processes says at its start: which devices it can wake, and `no reviewer` while comments wait. Both can run again at any time and change only what differs.

## 7. Enrol the first owner

Open `https://admin.example.org` in the browser you will work in, press "Make a staff key" and copy the public key it shows. It is no secret. Add it to the site file and set the hub up again:

```sh
# offline machine
echo 'WS_STAFF_FIRST_OWNER_KEY=<the public key>' >> ~/whitespace-keys/site.env
~/whitespace-tools/deploy/keys.sh pack ~/whitespace-keys ~/whitespace-keys/site.env
cp -r ~/whitespace-keys/hub /media/stick/
```

```sh
# build machine
rsync -a --chown=root:root --chmod=D711,F600 /media/stick/hub/ root@<hub>:/etc/whitespace/ && rm -r /media/stick/hub
ssh root@<hub> '/opt/whitespace/current/deploy/setup.sh hub worker && journalctl -u ws@api -o cat | grep "first owner is enrolled"'
```

Type the `staff` of that line into the admin app. You are signed in as the owner. Enrol a second owner, or a second key of your own, the same day: an owner who loses the only key needs the database to come back.

## 8. See that you would hear of trouble

```sh
# build machine
ssh root@<hub> 'NOW=$(($(date +%s) + 25 * 86400)) /opt/whitespace/check.sh'
```

This asks what will be overdue in 25 days: the three key certificates and the backup. The lines must arrive at your alert address. Do the same on the database server. To see the alert of a fault, run `systemctl stop ws@worker` on the hub: within seven minutes a line says that it does not run, and after `systemctl start ws@worker` another says that this is over. To see the alert of a waiting case, make two accounts, one of them in a private window, report a post of the first with the second and wait five minutes. Decide the case in the admin app afterwards, and delete the second account. This needs `invited`, see below. Run this drill once a month on both servers.

**The drill for the night.** Once a month one of the people on call sends a mail to the address for authorities, at an hour the others do not know. Write down how many minutes passed until somebody moved it. The servers see that an address took the line, not that a phone made a sound: only this drill shows it. If three in a row take more than 20 minutes, change the list or how it rings.

### What only a watch from outside notices

Each server looks at itself and at the hub's public address, so the hub's loss is told by the database server. The servers cannot tell you that:

- both are gone, or the provider's network or account is;
- the database server is switched off: the hub then says that its own address does not answer, but nothing once both are quiet;
- the hub answers the servers and nobody else, because the domain, the DNS or a route on the way is broken;
- the alert address takes no more lines, or an alert no longer reaches your phone.

So let something watch from another provider's network that shares nothing with the two servers: an uptime service, or a small machine of your own with a timer and `curl`. It has to:

1. ask for `https://hub.example.org/costs/months?limit=1` every five minutes. That answer comes from the database, is public and holds nothing of a person. Anything but status 200 within 30 seconds, twice in a row, is a fault. `/readyz` answers 404 from outside;
2. ask for `https://app.example.org/` and `https://admin.example.org/` the same way;
3. warn when a TLS certificate has less than ten days left;
4. reach you on a way of its own, not through `ALERT_URL`.

Stop Caddy on the hub for ten minutes once, before you open it to others, and see that the alert arrives.

## Open the hub step by step

`WS_API_SIGN_UP` in the site file says who can create an account. Whoever has one signs in on a new device in every case. The example starts closed:

1. **`nobody`**, while you set the servers up. The welcome screen says so and still offers the sign-in, the legal texts and the report without an account.
2. **`invited`**, for your own accounts and the drill above, then for the people you know. Change the line, run `pack` and the commands after it as for a renewal, without `certify`, and make links on the hub:

   ```sh
   # build machine
   # one link for a group of friends: 20 accounts within 14 days
   ssh root@<hub> /opt/whitespace/current/deploy/invite.sh 20 14
   # 200 links for a list of 200 people, one account each, within 30 days
   ssh root@<hub> /opt/whitespace/current/deploy/invite.sh 1 30 200 > ~/invitations.txt
   ```

   Make the next links when the moderators keep up. No restart is needed. Nobody can print a link again: the hub keeps only a hash of its code. A link cannot be called back either: if one gets around, it lets in at most the accounts you made it for, so keep the number and the days small.
3. **`everybody`**, once the moderators can take a crowd, two people are on call and three drills for the night in a row took at most 20 minutes. Before that, set `WS_API_HOSTING_PROVIDER` and the lines after it, so that the public cost page names your provider and its own statement on energy, and read that statement: the plan runs the platform only on renewable energy. [Work out the electricity](#electricity-for-the-public-pages) of your servers too. Links that are still out lead to the same welcome screen, which then asks for no code.

You can go back a step at any time, for example to `nobody` while spam comes in. Who began to create an account before the restart has ten minutes to finish.

## Electricity for the public pages

`WS_API_SERVERS_WATTS` and `WS_API_STORED_TB_MONTH_WATT_HOURS` say how much electricity your servers take, for the cost page and for "Your footprint". Nobody measures it for you, so each is a range. For the servers that `infra/` declares as it stands, `5-40` and `1000-10000` fit. [Decision 0019](decisions/0019-electricity.md) shows that calculation with its sources.

Work the first one out anew whenever you rent a server or give one up:

1. For a dedicated server, take its idle and its maximum power from the provider's product page.
2. For a cloud server, take its share of a dedicated server of the same kind: by threads at idle for the low number, by memory at maximum for the high one.
3. Add 0.3 to 1.9 W for each terabyte of disk, times the copies the provider keeps, and the same for the backup space.
4. Multiply by the provider's factor for cooling, its PUE. Hetzner states 1.10 to 1.16.

The second one changes only with the kind of disk or the number of copies. If the provider tells you the power itself, use that and make the range narrower.

## Open the closed parts

Three parts of the hub are closed until a line in the site file opens them. Open them in this order, and each only once everything in its row is true:

| Line | What it opens | What has to be true before |
| --- | --- | --- |
| `WS_OPEN_PROJECTS=on` | A project can go public, 7 days after its owner announced it, with the names of its members | The owner of the platform confirmed that an organisation whose page a moderator removed invites nobody until it is back: question 11 of [decision 0007](decisions/0007-organisation-voice.md), built that way |
| `WS_OPEN_VOICES=on` | An organisation publishes under its own name, and people can follow it | Step 18 of [decision 0007](decisions/0007-organisation-voice.md) is done. Everybody's app has step 19e, or it refuses the posts of an organisation whose main key was replaced: question 1 there. The owner of the platform decided whether it is enough that a moderator can remove what an organisation published and not suspend it. The terms say who answers for what an organisation publishes. The privacy statement says that its owners and admins see which member published a post |
| `WS_OPEN_PAID_WORK=on` | An organisation pays for work, by the part or by the month | The two lines above, and [payments](#payments) with a key. The answers to all questions in section 12 of [decision 0011](decisions/0011-collaborations.md), and what step 17 of [decision 0006](decisions/0006-money.md) has to show. The tax adviser's answer to question 2 of [decision 0014](decisions/0014-vat-on-the-commission.md): if the platform itself sells the work, somebody has to build step 12 there first. The terms say what a payer and a recipient agree to |

The terms and the privacy statement are the operator's: [What the operator must write](legal-texts.md).

For each part:

1. Write the line into the site file, run `pack` and the commands after it as for a renewal, without `certify`. `setup.sh hub worker` prints a line `which parts are open` for each of the two processes: both must say the same.
2. Only then pack a release whose app shows the part, and do so for every later one. An app with the switch on a hub that is still closed offers people what the hub refuses.

   ```sh
   # build machine: the first with public projects, the second with a voice for
   # organisations, the third with working together, which paid work needs
   export EXPO_PUBLIC_PROJECTS=on
   export EXPO_PUBLIC_VOICES=on
   export EXPO_PUBLIC_COLLABORATIONS=on
   deploy/release.sh https://hub.example.org https://app.example.org /media/stick/root.public ~/releases
   ```

   The builds for phones take the same switches, and wait for the hub in the same way.

**The hub and the worker always open the same.** `pack` gives both the same lines. If they still differ, the worker does not run: it stops within ten seconds, writes which side opened what into `journalctl -u ws@worker`, and starts again by itself once both agree. `watch.sh` tells you that it is away. With a worker on a server of its own, copy the new `worker.env` there in the same step.

**Close a part again only in an emergency.** Take the switch out of the app first. What is public stays public, and each partnership ends before its next charge. An organisation publishes nothing new, and nobody newly follows one. What it published stays until its page goes.

## What runs by itself

| When | What |
| --- | --- |
| At once | systemd starts a service again that failed |
| Every minute at the latest | The database's log goes to the backups |
| Every minute, day and night | The database server looks into the mailbox for authorities and calls the people on call while a mail lies in its inbox |
| Every four minutes, day and night | The database server calls the people on call while an order of an authority is entered and not decided, or a post or a story is withheld for a picture that a list of known pictures of child abuse knows |
| Every four minutes, day and night | The database server posts one line when a new case or complaint waits for a moderator: how many wait, whether one was reported as a danger to a child, to life or to safety, whether one was reported as against the law, how many orders of authorities have no answer, and after how many orders for information an owner has to tell the person. Again when a waiting case is first reported as one of the two, when an order is decided, or asks for information, and has no answer a day after its entry, when an owner has to tell a person, and a day after the last alert if anything still waits. An alert that did not arrive is tried again |
| Every minute | The database server posts one line for each change of staff: a member enrolled or revoked, a key added or revoked, other roles. "When staff was changed" says what to do. An alert that did not arrive is tried again, before any later one |
| Every five minutes | The database server keeps the hash of the staff log's newest entry in a file of root, and looks whether the log still says what it said at the last one. "When the staff log was changed" says what to do if not |
| Every five minutes | `watch.sh` on each server looks whether its services and background steps run, whether the hub answers at its public address with something from the database, and, on the database server, whether a comment waits for its review or a video for its smaller versions for more than an hour, whether the payments add up, and whether an objection to a paid part waits for a decision for more than ten days. A fault that is still there a minute later is posted once when it begins and once, with `over:` before it, when it ends. A line that did not arrive is tried again |
| Every hour | New files go to the backups |
| Every night | A full backup of the database |
| Every day | `check.sh` posts what is overdue: a step of the hub that stopped for good, a day on which the hub gave up a video and finished none, a disk or volume more than 80 percent full, a volume that is not mounted, a backup older than a day, a key or TLS certificate with less than ten days left, emails of the hub that were held back, never went out or wait for more than an hour, a mail in the spam folder of the mailbox for authorities |
| Every day | Ubuntu's `unattended-upgrades` installs security updates, those of Postgres and Caddy too |

Caddy renews the TLS certificates itself.

## Every three weeks: renew the key certificates

The certificates of the hub's keys hold for 30 days. When they end, the hub stops signing and refuses to start. Put a date into your calendar; `check.sh` asks from ten days before the end on.

```sh
# offline machine
~/whitespace-tools/deploy/keys.sh certify ~/whitespace-keys
~/whitespace-tools/deploy/keys.sh pack ~/whitespace-keys ~/whitespace-keys/site.env
cp -r ~/whitespace-keys/hub /media/stick/
```

```sh
# build machine
rsync -a --chown=root:root --chmod=D711,F600 /media/stick/hub/ root@<hub>:/etc/whitespace/ && rm -r /media/stick/hub
ssh root@<hub> /opt/whitespace/current/deploy/setup.sh hub worker
```

The hub is away for a few seconds, and Caddy holds requests that long.

## When a disk is 80 percent full

`check.sh` names the disk. `/` holds the releases, the caches and the journals: delete old folders in `/opt/whitespace/releases`, except the current one and the one before. `/srv/whitespace` is the volume. Raise its size in `~/whitespace.tfvars`, `storage_volume_size_gb` for the hub's and `database = { volume_size_gb = ... }` for the database's, and let the file system grow into it while everything runs:

```sh
# build machine
tofu -chdir=infra apply -var-file="$HOME/whitespace.tfvars"
ssh root@<server> 'resize2fs "$(findmnt -nro SOURCE /srv/whitespace)"'
```

A volume never shrinks again. How many accounts fill one depends on `WS_STORAGE_MAX_ACCOUNT_BYTES`: the site file has the arithmetic.

## When something hangs, or gets too small

systemd starts again what fails, and `watch.sh` tells you what stays away. For the rest an owner has these commands:

| What | How |
| --- | --- |
| A service hangs | `ssh root@<server> systemctl restart ws@api`, or `ws@worker`, `ws@ops`, `caddy`, `postgresql@19-main` |
| A server hangs | `ssh root@<server> reboot`. If SSH does not answer: the console, the server, "Power", "Reset" |
| A server is too small | Write the larger `server_type` into `~/whitespace.tfvars` and apply. The server is off meanwhile, and since its disk grows too, it cannot go back to a smaller type |
| A transcoder too many | Take its address out of `WS_TRANSCODER_URLS`, run `pack`, carry `hub` over and run `setup.sh hub worker`. Then lower `size` in `~/whitespace.tfvars` and apply. It holds nothing |

**Each `apply` needs a token of its own**, as in step 2, and a second person who has read the plan:

```sh
# build machine
umask 077
read -rs HCLOUD_TOKEN && export HCLOUD_TOKEN
tofu -chdir=infra plan -var-file="$HOME/whitespace.tfvars" -out="$HOME/change.tfplan"
tofu -chdir=infra apply "$HOME/change.tfplan"
tofu -chdir=infra plan -var-file="$HOME/whitespace.tfvars"
rm ~/change.tfplan
```

The last plan must find nothing to change. The file of the first one holds the Storage Box's password. Then delete the token in the console.

Both people need a key on every server, a login of their own to the console with two-factor authentication, and the offline keys within reach. If only one has them, nobody can help while that one is away.

## Another person's SSH key

The provider puts the keys of `ssh_public_keys` on a server when it makes it, and never again. Add the new one there for the servers to come, and by hand on each that runs:

```sh
# build machine
ssh root@<server> 'cat >> ~/.ssh/authorized_keys' < new-person.pub
```

Add the person's address to `ssh_allowed_ips` and run `tofu apply`, which changes the firewalls while everything runs. To take a key away, delete its line in `/root/.ssh/authorized_keys` on every server, and the key in `ssh_public_keys`.

## When staff was changed

The line `staff: member ... enrolled member ..., now owner` names who did it, to whom and when, by staff ids: the hub knows no names, so write down on paper which id belongs to whom. A key has the short id that the admin app shows. The roles after `now` are those at the time of the line. Ask whoever did it, not in the chat that shows the line.

If none of you did it, somebody else has the key of the member that the line names first. At once, as another owner: revoke that member in the admin app under "Staff", then every member and key this one added, and read in the staff log what else they did. If no other owner is left, or every owner's key may be in strange hands, stop the hub with `systemctl stop ws@api` first.

While the alert address is away the lines wait on the server and arrive later, all of them and in their order. `whitespace-staff-changes failed or does not run` waits with them, so nothing tells you meanwhile: that is why the drill of step 8 matters. A database server that is set up anew tells only what changes from then on. A member that somebody writes into the database without the hub has no entry in the log and gets no line.

## When the staff log was changed

The line `whitespace-staff-log failed or does not run` says that the staff log lost an entry or that one says something else than before, or that the check itself could not run. No route and no command of ours changes an entry, so somebody with a login to the database did, or a restore lost the last minute.

```sh
ssh root@<database> 'journalctl -u whitespace-staff-log -n 5; /opt/whitespace/staff-log.sh compare'
```

`compare` recomputes every line of `/var/lib/whitespace-staff-log/heads` from the log and says between which two the change lies. Each line has the time, the number and the hash of the entry that was the newest then, as the admin app shows them, and the SHA-256 of all entries up to it. A hash somebody copied in the admin app is compared by hand: `SELECT seq FROM staff.log WHERE hash = '\x<hash>'` finds its entry. What an entry said before is only in the backups of the last 14 nights.

The database server keeps no further line meanwhile. Once you know what happened, start a new file, and keep the old one: `mv /var/lib/whitespace-staff-log/heads /root/staff-log-heads-<date>`.

## When the payments do not add up

Every hour the hub compares its own record of money with the payment provider, and `watch.sh` posts what stays wrong. No hub takes payments yet, so none of these lines can come before one does.

| Line | What to do |
| --- | --- |
| `the provider and the ledger differ by ... at ...` | Look the object up at the provider. The hub reads a charge, a refund, a dispute or a payout again by itself, so one of these it could not enter, or the provider does not have it. It does not read a transfer again, nor one that was taken back: send the provider's event of it again first, and the line is over within two hours. If it stays, or if nobody knows the movement, write down who did what at the provider. The hub changes nothing: the correction is a new entry, which needs a developer |
| `the provider and the ledger differ at more than 20 objects` | The 20 oldest have a line each. So many at once have one cause: look at the worker's journal before you look at each object |
| `up to ... are missing at the provider to pay what is owed to others` | Add the amount to the balance at the provider, from the platform's bank account. Without it, transfers and refunds are refused |
| `the bank returned the payout ...` | Check the platform's bank account at the provider. The money is on the balance again and goes out with the next month's payout |
| `the ledger was not compared with the provider for more than a day` | Look at the worker's journal: `journalctl -u ws@worker`. The provider does not answer, or refuses the hub's key. The key also needs the right to list balance transactions |
| `nobody can tell whether the payments add up` | The database does not answer the script. Lines posted before stay until it does |

## When somebody writes about a bank account they did not set

Money of a recipient goes to their bank account at the payment provider. When the hub finds another one there, no money goes to it for 14 days, and the mail about it asks a person who did not set it to write to you before that day. The mail about a deleted account asks the same. No hub takes payments yet, so none of these can come before one does.

1. **Find the account at the provider,** by the name or the email address that it has there. The hub knows neither. Its transfers have the hub's id of the payment as their group (`transfer_group`).
2. **Hold it back in the admin app:** Payments, that payment, "Hold back the recipient's money". The staff log keeps it with your reason. It works for an account that was deleted here too. Take a payment to the person or organisation itself: the hold of one to a project keeps the project's money and leaves what its members have already.
3. **Find out who is right.** The provider checked the identity of the account's owner, so ask it to. Then the right bank account goes in, and waits 14 days too.
4. **Decide before the 87th day after the oldest payment in the account.** On that day the hold ends, and everything in the account goes to the bank account that stands there. The payment is in the list under Payments from the 80th day on. Let the money go if the right bank account is in, or refund it to whoever paid.
5. **If you cannot decide by then, pause the account's payouts** at the provider, at the account itself. This is the second choice: Stripe's pages say that a pause stops payouts that we start too, but nobody has tried it, and a test account cannot show it. So look on the 87th day whether the money is still there. The staff log does not have the pause, so write down who did it and why. The provider wants money gone within 90 days of its payment, so ask it what to do with money that stays longer.

## Change the franking key

The key tags each encrypted message, so that a receiver can report it. No date asks for a new one. [Changing the franking key](../README.md#changing-the-franking-key) in the README says what each key does. The keys before the current one stay in `franking.retired`, one on each line: without them nobody can report the messages of their time.

```sh
# offline machine
umask 077
cat ~/whitespace-keys/secrets/franking.key >> ~/whitespace-keys/secrets/franking.retired
openssl rand -hex 32 > ~/whitespace-keys/secrets/franking.key
```

Then copy `~/whitespace-keys` to the second disk again, and run `pack` and the commands after it as for a renewal, without `certify`. One round is enough, since one hub process runs. If the current key leaked, leave out the `cat`. If a retired key leaked, change nothing else and delete its line in `franking.retired`.

## Change a legal text

Keep the old version with its dates, change the file in `~/whitespace-keys/legal-texts` on the offline machine, and run `pack` and the commands after it as for a renewal, without `certify`. To take a file away, for a text you no longer offer in one language, delete it in `/etc/whitespace/legal-texts` on the hub too: the copy only adds and replaces. The hub reads the texts at its restart, which `setup.sh` does.

## Update

```sh
# build machine
deploy/release.sh https://hub.example.org https://app.example.org /media/stick/root.public ~/releases
rsync ~/releases/whitespace-<version>.tar.gz root@<hub>:
ssh root@<hub> 'tar xzf whitespace-<version>.tar.gz && whitespace-<version>/deploy/setup.sh hub worker'
```

`setup.sh` stops the worker and `ws-ops`, starts the new hub, which migrates the database, and then starts the new ones. With a worker on a server of its own, stop it there first and set it up last. Run `setup.sh database` from the new release too when `deploy` changed, after the hub: it gives rights to tables that the new hub makes. Run `setup.sh transcoder` last: conversions that run go on, and a hub and a transcoder of different versions make a video wait at worst. With [`ws-ops`](#the-servers-in-the-admin-app), the Infrastructure section then says whether every program runs the same version.

### The way back

```sh
# hub server
ls /opt/whitespace/releases
/opt/whitespace/releases/<version before>/deploy/setup.sh hub worker
```

This works as long as the new release brought no migration. An older hub refuses a database that a newer one migrated, and says so. Then the way is forward: revert the change in a commit that keeps the migration, and release that. Do not go back to an older state of the database: accounts deleted since would return.

## When somebody who cannot sign in asks

Somebody who lost their devices and has no passkey, no key file and no 24 words still has a right to a copy of their data and to its deletion, and an answer within a month. So may a parent or an heir. For an authority read the next section. Whoever has one of the three does both in the app, on the account screen, after signing in with it if need be: send them there. A device that just signed in exports at once, and can delete the account 14 days later. The app names the day. Whoever is signed in and has none of the three exports in the app. Only the device that made the account can then delete it, as long as it still holds the key. If the account allows the way back by mail, send them to "I cannot get in" on the sign-in page. It takes 14 days, and the deletion 14 more. Otherwise the deletion is yours to do.

**Know who is asking.** This is the hard part, and the hub helps little: it knows no phone number and no legal name. An account can have a confirmed email address where [emails](#emails) are on, and no command and no screen shows it to you: never ask the person to prove it by a mail you write yourself.

- *What proves nothing:* the handle, the name, the account id, what the account published and when. Anyone can read that. An identity card says who a person is, not that the account is theirs. A signed-in phone proves only who has the phone: that is why the app asks for a passkey, a key file or the words before it deletes.
- *What speaks for them:* the name and email address in a report of illegal content that the account sent, or that the payment provider confirms the person behind an account that takes payments. Both can be missing, and the first is only what somebody typed.
- *For somebody else's account* you need both: that the account belongs to the child or the dead person, and that the one who asks may act for them.
- *The right account:* a handle can change hands after 30 days. Ask when they had it, and compare with "Made on" and "held since" that the commands show. If the handle is held since a later day, it is another person's account: stop.

**If you are not sure, refuse, and say so in writing.** A stranger with a good story gets somebody's messages to moderators, their follows and their payments, or ends their account. Never:

- send an export to an address nobody checked. Hand it over in person, or encrypted to a key you got from the person face to face;
- tell the one who asks what the account holds, or what would have convinced you;
- act on a phone call, or because it is urgent.

**Both commands** first show whose account it is, then ask you to type its handle. Compare the dates before you do: up to there nothing has happened, and no log entry is written. `--confirm <handle>` goes on without asking, for a script.

**Export.** `<owner>` is your staff id, as the admin app shows it. The hub needs an enrolled owner (step 7), and writes to the staff log what you state: nothing proves that it is you. The reason names your own file on the request, never the person.

```sh
# hub server, as root, over `ssh -t`
( set -a; . /etc/whitespace/api.env
  /opt/whitespace/current/bin/ws-api --export-account <handle or id> --for-the-person --by <owner> --reason "asked by the person, file 14" --to /root/export-14.jsonl )
```

The file is in the clear and only root can read it. `/root` is in no backup. Copy it with `scp` to an encrypted disk, run `rm /root/export-14.jsonl` on the server at once, and delete your copy once it is handed over. If the server fails during the export, a part of the file stays: delete that too.

**Deletion.**

```sh
# hub server, as root, over `ssh -t`
( set -a; . /etc/whitespace/api.env
  /opt/whitespace/current/bin/ws-api --delete-account <handle or id> --by <owner> --reason "asked by the person, file 14" )
```

It is the deletion the app makes, and nobody can undo it. If the person still has their keys, every device is signed out at its next request, and their passkeys, key files and 24 words open nothing any more. The hub does not warn them. An account with an email address gets one mail that says it was deleted.

**The record** is an entry in the staff log, which the admin app shows and nobody can change. It is there also when an export failed. The reasons are beside it, and one that names a person after all must be corrected:

```sh
# database server
runuser -u postgres -- psql whitespace -c "SELECT seq, to_timestamp(at), action, encode(actor, 'hex') AS owner, encode(resource, 'hex') AS account, reason FROM staff.log JOIN identity.operator_reasons ON entry = seq ORDER BY seq"
runuser -u postgres -- psql whitespace -c "UPDATE identity.operator_reasons SET reason = 'asked by the person, file 14' WHERE entry = <seq>"
```

## When an authority asks for information about somebody

Give nothing out by phone, by habit or because it is urgent. The exception is a life in danger: then the police can ask by phone and send the order after it. Call them back first, on the number you look up yourself.

1. **Check the order.** It is in writing, names a law, and comes from the office it says: call the number you look up yourself, not the one in the letter. If you are not sure that the law fits, ask a lawyer before anything goes out.
2. **Enter it** in the admin app under "Orders for information", with the day until which nobody may tell the person, if it names one. Do not write there about whom it asks. The page shows the order id and the command.
3. **Write only what it asks for.** `--records` names the parts of the export: `identity` (the id, the devices, the accepted terms), `profiles`, `social`, `posts`, `comments`, `stories`, `media`, `moderation`, `notifications`, `organisations`, `projects`, `messaging` (who is in which group), `payments`, `collaborations`, `costs`. The command shows whose account it is and asks for its handle, as above: a handle can have changed hands since the day the order speaks of. Run it again, with all parts, if the order asks for more.

```sh
# hub server, as root, over `ssh -t`
( set -a; . /etc/whitespace/api.env
  /opt/whitespace/current/bin/ws-api --export-account <handle or id> --order <order id> --records identity,profiles --by <owner> --to /root/order-15.jsonl )
```

4. **Take out what the order does not name.** A part can hold more than it asks for, also about other people. Then send the file encrypted, never as a plain attachment, and the password by another way. Remove the file on the server at once, as above. A file named `.unfinished` beside it is one that a stopped command left: remove it too, and send nothing of it.
5. **Answer and say so** in the admin app. The page has the words, also for when there is nothing to give. After that the command writes nothing more for this order.
6. **Tell the person** with the button there, as soon as the law and the authority let you. The hub never does it by itself. If the authority names no day but wants silence, ask it for one. From that day on, the alert asks you every day, until you tell the person or enter the authority's letter with a new day.

If somebody asks whether an authority asked about them, do not answer before you know that you may: what the app shows them is what you told.

If an authority asks you to preserve data first, export at once with the order it sends, keep the file offline and encrypted, and delete it when the time it names is over and no order for it came.

The hub holds no name, birthday or phone number of anyone, but for what somebody wrote in a report or a public legal notice, and no network address. It holds the confirmed email address of an account that has one, in the part `identity` of the export: give it out only if the order asks for it. Nobody here can read private messages. The address through which Apple, Google or a browser maker wakes a device is in no export: ask a lawyer if an order names it.

## When an authority asks for removed terrorist content

What a moderator removed as terrorist content, or what an authority ordered removed as such, stays on the hub for 184 days, for complaints, court cases and the investigation of terrorist offences (article 6 of Regulation (EU) 2021/784). No page of the admin app shows it. Check the order as above: call the number you look up yourself. Give the authority only the case it names. The admin app shows the case id in the staff log.

A picture that a list of known pictures of child abuse knows is kept in the same way, for the police, until a moderator says that the match is wrong. The same command hands it out, also before its author reads the decision. The directory then holds such pictures: open none of the files, send none by mail, and ask the police how they want to get them.

```sh
# hub server, as root, over `ssh -t`
( set -a; . /etc/whitespace/api.env
  /opt/whitespace/current/bin/ws-api --export-kept <case id> --by <owner> --reason "order of a court, file 15" --to /root/kept-15 )
```

The new directory holds `removal.json`, with the words and the signed records, and each file of its media, named by its content id. `held` is false for a file the hub does not have, such as one on a person's own storage node; a damaged or missing file has `error` too, and the command says so. Handle the directory like an export: copy it to an encrypted disk, run `rm -r /root/kept-15`, and delete your copy once it is handed over. Do not open the files out of curiosity: the entry in the staff log names you.

If an authority or a court asks for longer because proceedings are open, set the last day as YYYY-MM-DD, at most about a year away. An open complaint does not hold the copy. Nothing sets an earlier one: a reversed decision ends it, and so does the day.

```sh
# hub server, as root, over `ssh -t`
( set -a; . /etc/whitespace/api.env
  /opt/whitespace/current/bin/ws-api --extend-kept <case id> --by <owner> --reason "order of a court, file 15" --until <day> )
```

## Restore

The same command fills a new, empty server. After `tofu apply` has made it, copy its folder and the release as in step 6, then:

```sh
# database server, if it was lost
tar xzf whitespace-<version>.tar.gz
RESTORE=1 whitespace-<version>/deploy/setup.sh database
# hub server, if it or its volume was lost
tar xzf whitespace-<version>.tar.gz
RESTORE=1 whitespace-<version>/deploy/setup.sh hub worker
```

If both were lost, start with the database. Switch the old database server off first if it still runs: two servers must not write to one backup.

`infra/` refuses to replace the database server or a volume, on purpose. For a lost server that still exists there, rebuild it in the console and set it up; for a volume that is gone, `tofu state rm` it and apply. The database server's rebuild protection refuses the rebuild at first: lift it in the console, and the next `tofu apply` sets it again. A new server or volume has a new address or id. Correct `DATABASE_IP`, `APP_IPS` and the volumes in the site file, pack again and carry both folders over before `setup.sh`, and correct the DNS if the hub's public address changed.

**On a hub that takes payments, look at Stripe before `ws@worker` starts.** A restore can lose the last minute, and with it transfers that the hub had just sent, which the worker could then send a second time. No setting stops the transfers alone, so leave the whole worker off: run `systemctl stop ws@worker` on a hub server that still runs before you restore the database, and restore a lost hub server with `setup.sh hub` instead of `setup.sh hub worker`. Then compare the newest transfers in Stripe's dashboard with those the hub knows, on the database server:

```sh
runuser -u postgres -- psql whitespace -c "SELECT id AS intent, transfer_id, payment_id, state FROM payments.transfer_intents ORDER BY sent_at DESC LIMIT 50"
```

A transfer at Stripe names its `intent` in its metadata. If the hub has that intent, the worker finds the transfer itself, also when `transfer_id` is empty here. If it does not, reverse the transfer in the dashboard, since the hub makes it again. Then run `setup.sh hub worker` without `RESTORE`.

The hub can be away for days or weeks: it keeps every photo whose post still exists and shows them again a few minutes after the start, while stories that ended and photos that were deleted go at the start.

Rehearse this twice a year on two fresh servers with a Storage Box snapshot, and delete the servers afterwards. A backup nobody has restored is a guess.

## What the backups hold, and for how long

- **The database**: 14 nightly backups and the log from the oldest on, made by pgBackRest and encrypted with AES-256 on the database server.
- **The files**: hourly snapshots of the last 14 days, made by restic and encrypted with AES-256 on the hub server.
- **Snapshots of the Storage Box**: seven daily ones, which the servers' keys cannot delete. Both servers use the box's one account, so each can delete the other's backups in it; a sub-account for each is not set up yet.

So what a person deletes is gone from the backups after at most 22 days: 14 until the last backup that holds it expires, and eight until the last snapshot of that backup does. If backups fail, the last good ones stay longer, and `check.sh` says so.

**Deleted accounts do not come back.** A restore replays the database's log to its end, so every deletion the hub accepted is there again, and so is every deleted post, revoked device and block. `restore.sh` offers no earlier point. The files may be older or newer than the database: at its start the hub removes each file the database does not name. What a restore can lose is the last minute before the database server was lost, the time the log takes to leave it. An account deleted in that minute is back, and its owner has to delete it again. A photo uploaded since the last hourly backup is lost if the hub's volume is lost; its post says that the photo is missing.

## What only a real server shows

`deploy/prove/run.sh` shows sign-ups, posts with photos, a restart, an update and its way back, the loss of both servers, and videos with and without the server that converts them, on containers. It cannot show:

- certificates from Let's Encrypt over port 443, and their renewal;
- the provider's firewall, network and volumes, and mounting them after a reboot;
- a Storage Box's SFTP server and its snapshots;
- a phone that rings at night, and the mail provider's IMAP server and spam filter;
- an email of the hub that arrives, and what the mail provider does with it;
- what the provider answers `ws-ops`, and to `setup.sh` when it asks whether the token may only read;
- a push that arrives, which needs the services of Apple, Google and the browsers' makers;
- how much two cores and four GB carry.

So reboot both servers once after step 6, and read `systemctl --failed` and the app afterwards.

## Decisions

- **The hub server runs the worker too.** Each is a service with a user of its own, and the worker holds no secret but the database login, the push keys, the reviewer's token, the mail provider's password with the key of the email addresses, and what payments need. Rejected for the start: a worker server, which costs a machine before any load asks for it. `setup.sh worker` sets one up once `worker.size` is 1 and its address is in `APP_IPS`; copy `worker.env`, `site.env` and `legal-texts` to it.
- **systemd units, not containers.** Six programs on two servers, and a seventh on a third, need restart, limits, a user and a sandbox, which systemd gives, and Ubuntu updates the libraries under them. Rejected: containers, which add a registry, a daemon that runs as root and images to rebuild for each security update.
- **A setting for each closed part, read by both processes, and a worker that does not run beside a hub that opened something else.** Each records what it opened in the database. Rejected: a warning in the log, which nobody reads while partnerships end; a hub that refuses to start, since people would lose the whole platform over a setting of the worker; one setting of the hub's that the worker reads from the database, since the worker needs the payment settings beside it anyway, and would start with nothing open while the hub has not come up yet.
- **Postgres 19 from the Postgres project's repository**, the version CI tests against. Rejected: Ubuntu's 18, which no test of ours runs on.
- **Caddy from its own repository.** It renews certificates over port 443 alone, prefers ML-KEM and is one file to configure. Caddy uses Go's TLS, which has the same key exchange as the rustls of our own programs. Rejected: Ubuntu's Caddy, too old for ML-KEM; nginx, which needs a second program for certificates and port 80 open.
- **Postgres traffic crosses the provider's private network without TLS.** The hub's database driver is built without it. The private network is separate from other customers', not encrypted. Rejected for now: TLS in the driver, which adds dependencies to every binary; WireGuard between the servers, which is one more key to keep.
- **The log of the database goes to the backups all the time**, through pgBackRest. Rejected: a nightly dump with a list of the accounts deleted since. It loses a day, and it brings back deleted posts and revoked devices.
- **The servers can read their own backups.** Both tools encrypt with a password the server holds. Rejected: encrypting to a public key, which stores every photo anew each time, and a server that is taken over already gives up what the backups hold.
- **Ubuntu's `aomenc` encodes the smaller versions of photos, in a process without a network for each.** `ws-api` asks `ws-avif.socket`. The hub has what it wrote decoded, and compares it with the photo. If any of this fails, the photo gets JPEG versions, and `journalctl -u ws@api` says "a version of a photo is a JPEG, not an AVIF" and why. Look into "the encoder wrote another picture": a few such lines can be photos that are hard to encode, but the encoder could also have been taken over. [Decision 0017](decisions/0017-modern-photo-formats.md) says why it is this program and not one in the release.
- **Ubuntu's `aomdec` decodes the photos that come as AVIF and the smaller versions, in a process like that.** `ws-api` asks `ws-avif-decoder.socket`. If that fails, `journalctl -u ws@api` says "an AVIF was not decoded". The hub then does not take the photo, and the app is to send a JPEG instead; a smaller version becomes a JPEG.
- **A fetch from an address that a stranger named runs as a user of its own.** `ws-api` asks `ws-fetch.socket`, and so does `ws-worker` for a push to the server of a distributor. Systemd starts a process for that one fetch, and nftables refuses the user `ws-fetch` everything but the server's resolver and port 443 of public addresses. The socket loads that rule itself before it opens: if the rule does not load, the hub fetches nothing. Rejected: the rule in `/etc/nftables.conf`, which loads as a whole or not at all, so that a server without the user would start without its input filter. Rejected: `IPAddressDeny=` in the unit, which systemd leaves out with no more than a line in the journal where it cannot set it up. The server's resolver has to be on a loopback address, as Ubuntu's is.
- **The server for videos holds the site file and no secret, and its own firewall keeps it from the private network.** The rule stops whoever breaks out of a conversion without becoming root. Root can delete it, and then stands before what the other servers' own firewalls let in, SSH, for which it has no key. Rejected: a rule at the provider, whose firewalls do not see the private network; and the conversion on the hub's server, beside its keys.
- **A video that waits is told by the database server**, from the number of times its job was put off. Rejected: a look at port 8090 from the hub, which starts a job for each look and still does not see a job that is refused.
- **Secrets are files only root reads.** systemd passes each service its own. Rejected: a secret store, one more service to run and to unlock.
- **`ws-ops` runs on the hub's server, with a token that may only read.** Rejected: a server of its own, one more to pay for and to update, to guard a list of names; and a token that may write, which can delete every server and does not belong on the one the public reaches.
- **Exporting or deleting an account without its keys is a command on the server.** Whoever has root there can read the database anyway. Rejected: a staff route, with which a stolen staff key could take every account.
- **The keys of Apple and Google and the reviewer's token are files beside the other secrets.** `pack` reads them each time, so a renewal of the certificates keeps them, and it says what is missing. Rejected: lines in the site file, which goes to both servers and which people send around.
- **The database server says that a case waits.** It has the tables, the alert address and `curl`, and it speaks also while the hub or the worker is down. Rejected: the worker, which would need the address, a client for `https` and a table for what it has said. The cost: a script reads the moderation module's tables, and `deploy/prove/run.sh` is what notices when they change.
- **One alert for all that waits, and the day counts from the last one.** Rejected: a clock for each case, which sends several lines a day about the same queue.
- **A fault is told when it begins and when it ends.** `watch.sh` keeps on each server the lines it has told. Rejected: a line at each look, which teaches people to ignore them; and a monitoring system, one more service to run, which would be lost with the servers it watches.
- **Without a reviewer in the site file, waiting comments are no fault.** `pack` and the start of `ws-worker` say so already. A comment the review puts off, because comments are closed or somebody blocks somebody, does not count either: the script repeats the queue's conditions, and `deploy/prove/run.sh` notices when the tables change. Rejected: an alert from the worker, which cannot speak when it is down.
- **The head of the staff log lies in a file of root on the database server**, and the server compares it by itself. No login to the database, the hub's and the superuser's included, can write there; whoever has root on that server can, as [the plan](PLAN.md) allows. The SHA-256 beside it covers every field, so a changed entry shows although its own hash was left alone. Not noticed are a change within five minutes of the entry, and one by somebody who owns the tables, knows this check and puts a view with the old entries in the log's place. The file goes with the server: a rebuilt one starts anew from the restored log. Rejected: a daily line to `ALERT_URL`, which somebody would have to compare by hand; a file on the hub, which holds the login that could change the log; the Storage Box, whose files both servers can overwrite; and a copy of the whole log, a second place with the ids of staff and accounts.
- **Each change of staff is told, whoever made it.** Whoever holds an owner's key can otherwise enrol somebody of their own, and only the staff log shows it, to whoever looks. Rejected: a line for each entry of the staff log, which tells people of every case a moderator opens and teaches them to ignore it; and an alert from the hub, which would need the address and a place for what it has told.
- **The database server says that the payments do not add up**, with the words the payments module wrote. A line names an object at the provider and an amount, and no person. Rejected: a line that only says that something differs, which a second fault would not change.
- **Calls for a mail of an authority go to addresses of their own**, `WAKE_URLS`, so that nobody takes one for a full disk. Rejected: `ALERT_URL` for both, which either wakes people for a disk or lets them sleep through an order.
- **An order calls until it is decided, from the next call after its entry.** Whoever entered it is awake, and it can wait for somebody else: a forged mail takes a second moderator. An order that needs an answer stands in the daily alert instead: the content is dealt with, and nobody gets up for a letter. Rejected: a call at the entry; and calls for orders about terrorist content alone, since a moderator can enter the wrong kind.
- **A mail calls until it is moved, not until it is read.** Rejected: the mark "read", which a phone sets when somebody touches the mail half asleep; and an acknowledgement at the server, one more thing to do and to protect.
- **An alert is one line to an address you name.** Rejected: mail from the servers, which providers block and nobody notices when it stops.
- **Invitations come from a command on the hub's server.** Whoever runs the hub has that access already. Rejected: a page in the admin app, which needs a role, log entries and a route that makes accounts possible, for something one person does a few times. It is the next step once somebody without access to the server invites people.

Not here: a pipeline that applies `infra/`, a standby, monitoring beyond the alerts above, how long the servers keep their journals, and the reviewer's model server. Comments wait until `WS_REVIEWER_URL` names one.
