# 0013: What the admin app does with the servers

Status: accepted, 2026-12-28, proposed 2026-12-24. Questions 2 to 5 of section 10 still wait for the owner, and until then the recommendations hold. It answers the last two parts of open question 9 in [the plan](../PLAN.md) and says what of "Infrastructure in the admin app" the first version builds. Applies to `bins/ws-ops`, `crates/ws-hetzner`, `crates/ws-core`, `apps/admin`, `deploy/` and `infra/`. Section 8 says what is built.

Marks: **[R]** read in Hetzner's public documentation on 2026-12-24, **[code]** read in this repository at `a5d0af0d`, **[?]** not checked. Everything else is a decision or follows from the marked facts. No server exists, so nothing was tried against the provider. Section 9 lists what waits for one.

## Decision

In the first version the admin app **shows** the servers and changes none. `ws-ops` runs on the hub's server with a token that may only read. It shows the servers and volumes, which version runs where, and the load.

Two people who both own the platform change things with commands: a restart, a reboot, a larger server, a new transcoder, an update. No token that may write exists except while one of them applies a change.

We do not build now: the restart of a service, growing or shrinking a pool, snapshots, cost entries proposed from the provider, the plan of a change in the admin app, and the second operator who confirms. Sections 1 and 5 say what has to be there first. Section 7 has the sentences of the plan.

**Why the reboot stays off.** It is built, but it cannot help when it is needed:

- The hub's server delivers the admin app [code]. When that server hangs, the page with the button is gone too.
- `ws-ops` checks each request against the hub's database [code]. When the database server hangs, it refuses everybody.
- The token for it can do everything in the project, not only a reboot (section 2).

So it would leave the most dangerous secret of the platform on a server all year, for the few cases in which both servers still answer. In those an owner can type `reboot` as well.

## 1. Each missing piece

| Piece | Do two people need it? | First version |
|---|---|---|
| Which version runs where | No. `cat /opt/whitespace/current/VERSION` on each server says it, except when a process was not restarted | Build, section 4. Small, and it shows an update that was forgotten on one server |
| Load | No. The provider's console draws the same numbers | Build last, section 4. It is the first piece to drop |
| `ws-ops` in the release | No, but without it the built part of the admin app never shows anything | Build, section 3 |
| Bill, or prices as cost entries | No | Do not build. Finance enters each invoice |
| Restart of a service | No. systemd restarts what fails, and `watch.sh` reports what stays away [code] | A command |
| Grow or shrink a pool | No | A command |
| Snapshot | No | Do not build |
| Second operator | Not while the admin app changes nothing | Section 5 holds the design |
| Plan and result of a change to `infra/` | No. The two read the plan together | A command |

### The bill

The API has no invoice and no amount spent, neither in the document of the Cloud API nor in that of the Hetzner API [R]. It has list prices (`GET /pricing`) [R]. An invoice covers one calendar month and can come up to 28 days after its end ([billing FAQ](https://docs.hetzner.com/cloud/billing/faq/)) [R]. It is one amount a month to type in.

An estimate from list prices would be wrong each month: hours are rounded up, traffic beyond the included amount is extra, and Object Storage has no price there [R]. An entry of the ledger cannot change [code], so each estimate would need a correction once the invoice comes, and the public cost page would show both.

What follows: the commission rate of a quarter is set from the 15th day after it, once each month has some cost [code]. The last month's invoice can come later. Its amount then goes into the next calculation, as the costs module does with every late cost. Nothing is lost, and nothing needs building.

Rejected: reading the invoices from the console by program, which needs a login that can do everything.

### Restart of a service

The provider knows servers, not the services on them. `ws-ops` would need a way onto each server.

| Way | Why not |
|---|---|
| An SSH key in `ws-ops` | Root on every server for whoever takes `ws-ops` over |
| A program of ours on each server that takes the order | One more listener with rights over systemd on every server |
| The hub ends itself when a signed request asks, and systemd starts it again | Works only while the hub answers, so not when it hangs |

`ssh root@<hub> systemctl restart ws@api` does it in seconds. An owner has that access, an operator does not (plan, "Staff and roles").

### Grow or shrink a pool

A new server from the provider is an empty Ubuntu. To take part it needs a folder from the offline machine, the release and `setup.sh`, and the other servers need its private address in their site file [code]. A button could rent the server and nothing more, and would have to delete one to shrink the pool.

- **Hub:** a second hub does not work yet. It needs a load balancer, and hosted storage runs on `hub-1` alone ([infra/README.md](../../infra/README.md)).
- **Transcoder:** `docs/deploy.md` has the steps. Taking one away: remove its address from `WS_TRANSCODER_URLS`, set the hub up again, lower `size`, apply. It holds nothing.
- **Worker, reviewer:** 0 today, at most 2 and 1.
- **A larger server** is what we need first when it gets tight: change `server_type` and apply. The server is off meanwhile, and once its disk has grown it cannot go back [R].

Also, OpenTofu keeps a state of what it made. A server that `ws-ops` rents or deletes is not in it, and the next `apply` would undo or repeat the change. Rejected: OpenTofu inside `ws-ops`, which puts the state, the Storage Box's password in it and the writing token into one process that the internet can reach.

What has to be there first: a server that sets itself up without a hand on a stick, a hub that finds its transcoders by itself, and a load that changes from day to day.

### Snapshots

**A snapshot would save nothing we need.** It is a copy of the server's own disk and leaves out attached volumes, and volumes have neither snapshots nor backups ([servers](https://docs.hetzner.com/cloud/servers/backups-snapshots/overview/), [volumes](https://docs.hetzner.com/cloud/volumes/overview/)) [R]. The database and the photos lie on volumes. What lies on the disks comes back with `setup.sh`.

**It would do harm.** The disk of the hub's server holds the hub's keys, the franking keys and the database's password [code]. The copy keeps them until somebody deletes it [R], also after we changed them.

What saves the data is there: the database's log goes to the Storage Box within a minute, the files every hour, and the box takes seven daily snapshots of itself [code]. Before something risky, `systemctl start whitespace-database-backup` makes a full backup.

### The plan and result of a change to `infra/`

One of the two writes the change as a pull request, the other approves it. Then, side by side or on a shared screen: `tofu plan -out=change.tfplan`, both read it, `tofu apply change.tfplan`. A second `tofu plan` that finds nothing to change is the proof of the result.

Rejected for now: a pipeline. It keeps the writing token and the state where every change starts, and whoever can change its definition can use both. It also needs a place for the state, which is still open (infra/README.md, "Where the state lives"). It pays off once more than two people apply changes, and only then is there a result for the admin app to show.

## 2. How far a stolen key gets

**What the tokens can do.** The provider has two kinds. "Read" may only send GET requests, "Read & Write" may send all ([documentation](https://docs.hetzner.com/cloud/api/getting-started/generating-api-token/), last changed in 2021) [R]. There is nothing in between, and a token holds for its whole project. A writing token can start a server in the rescue system, which opens its disk, or attach a volume to a server of its own [R]. **So it does not only delete everything, it also reads everything**, the database included. Delete protection does not help: the same token lifts it.

No GET answer of the two API documents has a field for a password or for a token's secret [R]. A reading token shows names, addresses, firewall rules, public SSH keys and load. We declare no DNS zones there, whose answers do hold a key.

| Stolen | First version | If the reboot were on, with a writing token |
|---|---|---|
| **A staff session of an operator** | Reads the lists and the load. Changes nothing | Reboots the hub's or the database server every five minutes and keeps the platform down until an owner revokes the key |
| **An operator's device** | The same: the staff key lies in the browser's storage and can be copied [code] | The same, also after the person closed the browser |
| **An owner's session or device** | Enrols staff, gives itself every role, revokes others, moderates. Still changes no server | Also reboots |
| **`ws-ops` itself** | A reading token, and what its database login allows: it can make the hub refuse staff requests and fill the database's disk (`bins/ws-ops/README.md`) | Reads, changes and deletes every server, volume and snapshot of the project |
| **The hub process** | As an owner's session, plus the hub's own data. No token | Also reboots, since it can enrol an operator |
| **Root on the hub's server** | Also the reading token | The same, if `ws-ops` had a server of its own |
| **The build machine while a change is applied** | Everything in the project | Everything |
| **A login to the provider's console** | Everything, or nearly: see below | Everything |

**What the hub never holds:** a token that may write, OpenTofu's state, an SSH key to another server, a login to the console, the root key. `ws-ops` holds the reading token, in a file that systemd hands to it alone. The hub's process cannot open that file.

**The writing token lives for one change.** An owner makes it in the console, applies, and deletes it there. `docs/deploy.md` says so in step 2. Rejected: one that stays on the build machine, which makes a lost laptop the loss of all data.

**The console is the strongest key we have, and nothing in this repository guards it.** Both people get a login of their own in the project, as owner and admin, each with two-factor authentication, which the provider offers for every account ([FAQ](https://docs.hetzner.com/cloud/general/faq/)) [R]. The role "Restricted" cannot delete servers, volumes or snapshots [R]. Whether it can open the rescue system the page does not say [?], so it is no safe way for a third person yet.

**Each change of staff is told.** Without it, a stolen owner session could enrol a member and only the staff log would show it, to whoever looks. Since step 2 the database server posts one line to `ALERT_URL` for each member or key that is added or revoked and each change of roles. Section 5 rests on it.

## 3. `ws-ops` in the release

**Where:** on the hub's server, as `ws@ops`, a user of its own under the unit that `ws-api` has. A token that can delete every server would not belong there. A reading one cannot. In `infra/` nothing changes. Rejected: a server of its own, one more to pay for and to update, to guard a list of names.

**Its secrets:** `secrets/hetzner.token` and `secrets/ops.password` on the offline machine, and `pack` puts them into the hub's folder. Without the token, `pack` says that the part is off, as for the others.

**Its database login** is `ws_ops`, with the rights in `deploy/ops.sql` and, from step 5 on, a look at the table of section 4. `setup.sh database` makes it once the staff schema is there, so the part is switched on after the first owner is enrolled. This also answers the open choice between the check against the database and a grant signed by the hub: **the check, as built.** The grant would protect the database from a taken-over `ws-ops`, but the hub's own login to it lies on the same server.

**Its address:** `ops.example.org`, a name of its own, since the admin app takes an origin alone [code]. Caddy ends TLS for it. Caddy as we install it has no rate limit, so `ws-ops` gets a small one: at most eight requests at a time, the rest get 503. In a flood the Infrastructure page is away, and the hub is not.

**The reboot is locked twice.** The token cannot do it, and `WS_OPS_ACTIONS` is off by default. Off, the route refuses before it asks the provider, the list says so, and the page shows no button but the sentence that an owner restarts the server. Rejected: deleting the built reboot, which works in its tests and waits only for a reason; and leaving the button, which could only ever fail.

**Is the token really a reading one?** `setup.sh` asks the provider to reboot a server that does not exist, with the highest id the provider allows. The reference gives 403 for "insufficient permissions" and does not name a reading token, so we expect 403 for one [?]. On 400, 404, 409 and 422 the request got past the token's right: it stops and says why. Any other answer is a warning, so that a provider that is away does not hold up a repair.

**Updates:** the hub changes the staff schema, so `setup.sh` stops `ws-ops` before the new hub starts and starts it afterwards, as it does with the worker.

## 4. Versions and load

**Versions.** `release.sh` compiles its version into `ws-api`, `ws-worker` and `ws-ops`. The first two write a row into a small table of `ws-core` at their start and every minute: program, host, version, started, last seen. `ws-ops` reads the table and adds itself. A row that is older than three minutes shows as "last seen at". The page marks versions that differ, and one that ends in `-modified`, which was packed from files nobody committed.

| Rejected | Why |
|---|---|
| The version in `/healthz` of the hub | The worker has no such address, and `ws-ops` would need a list of hubs |
| The file `VERSION` on each server | Says what was installed, not what runs |

The transcoder has no database and is left out. Different versions there make a video wait at worst (`docs/deploy.md`).

**Load** comes from the provider: `GET /servers/{id}/metrics` has processor, disk operations and the traffic of the public interface, for the last 30 days [R]. For each server the page says how many of its cores were busy, on average and in the busiest hour of the last day, and how much it sent. `ws-ops` keeps each answer for a minute. With the 12 servers that `infra/` allows at most, that is 720 requests an hour more, and 960 of the allowed 3600 in all while the service only shows. The last day is the last 24 full hours.

**What the provider cannot say:** how full the memory and the disks are [R]. `check.sh` reports a disk above 80 percent. Nothing reports the memory. A hub that takes more than 60 percent of it is ended and started again, and `watch.sh` reports a service that keeps restarting [code].

**No number about people.** The page has no accounts, no requests, no open connections and no queue length. Load is shown by the hour and for a whole server, which says little about any one person, also on a small hub.

Rejected: a monitoring service of a third party, which would learn when people use the platform; and one of our own such as Prometheus, a server and a login more for two servers. The alerts of `watch.sh` stay the way to hear of a fault. The page is for looking, not for being woken.

## 5. The second operator

Not built while the admin app changes nothing. It comes in the same change as a writing token, not after it. The design, so that nobody has to invent it then:

| Question | Answer | Rejected |
|---|---|---|
| Which actions? | The reboot of a `hub` or `database` server, which stops the platform for everybody. A worker, reviewer or transcoder needs one person: work waits meanwhile | Every action, which trains people to confirm without reading |
| Who confirms? | Another member who may operate, with a staff key that is at least **seven days** old | The age of the member: a stolen owner session can add a key to a member who has been there for a year |
| Why seven days? | The alert of step 2 names the new key on the first day. A week leaves time to read it after a holiday weekend | One day, which a thief can wait out on a Sunday |
| How long does a request wait? | 15 minutes, in the memory of `ws-ops`. The staff log names who asked and who confirmed | A table: a restart costs one more click |
| One operator only? | One request is enough, if the staff log shows no revocation and no change of roles in the last seven days | Without that condition a stolen owner session revokes the other person and is alone |
| Nobody else is awake? | An owner uses the command or the console | A button "urgent", which a thief presses first |

Owners count as operators, since they may do everything. Two owners therefore always need each other for these two servers.

**When does it pay off?** Once somebody operates the platform who is not an owner and must not become root. `ws-ops` then moves to a server of its own in `infra/`, away from the public one. In Helsinki the type we use for the transcoder costs 16.99 euros a month without VAT ([0008](0008-transcoding-service.md)).

## 6. What two people do instead

`docs/deploy.md` has a section "When something hangs, or gets too small" with these commands:

| What | How |
|---|---|
| A service hangs | `ssh root@<server> systemctl restart ws@api`, or `ws@worker`, `caddy`, `postgresql@19-main` |
| A server hangs | `ssh root@<server> reboot`. If SSH does not answer: the console, "Reset" |
| A server is too small | Change `server_type`, then the way of section 1. The platform is away for some minutes |
| A transcoder too many | Section 1 |
| An invoice arrives | Enter it under "Costs" for the month it covers. In the console a cost alert tells you of a surprise before that |
| Any change to `infra/` | A token made for it and deleted after it, a plan that both read |

**Both SSH keys go into `ssh_public_keys` before the first `apply`.** The provider takes them only when it makes a server [R]. Added there later, a key reaches new servers alone, and a changed list replaces none that runs (`infra/servers.tf`) [code]. On each running server it goes into `/root/.ssh/authorized_keys` by hand.

Both people need SSH, a console login and the offline keys within reach. If only one has them, the platform has one operator, whatever the staff list says.

## 7. What the plan says then

Step 1 changed "Infrastructure in the admin app":

- "**It shows** servers and storage, their state and load, and which version runs where. The provider gives no bill through its API, so finance enters each invoice."
- "**It changes nothing in the first version.** Owners restart, reboot and resize with the commands of the deployment guide. The service's token may only read. Actions come once somebody operates the platform who is not an owner, and with them the second operator of decision 0013."
- "**New servers, sizes, networks and deletions** are a reviewed change to the repository. An owner applies it with a token that exists only for that, after a second person has read the plan. A pipeline follows once more than two people apply changes."

The sentence before the three steps gets stronger: no stolen staff session can change or delete any server. Phases 3 and 8 and "Ledger" lose the provider's bill and the safe actions.

## 8. Build steps

Each is one change with its tests. The sizes are estimates.

| Step | What | Needs | Tested by | Lines |
|---|---|---|---|---|
| 1 | **Done:** the plan's sentences, the section of `docs/deploy.md`, the token that is deleted after use | The owner's answers | Review | 120 |
| 2 | **Done:** `deploy/staff-changes.sh`. One line to `ALERT_URL` for each change of staff, from the database server | Nothing | `deploy/prove/run.sh`: enrol, one line; a second look, none | 120 |
| 3 | **Done:** `WS_OPS_ACTIONS` and the limit of eight requests in `ws-ops`; the page without the button | Nothing | The service's tests, the admin app's browser suite | 250 |
| 4 | **Done:** `ws-ops` in `keys.sh`, `setup.sh`, the Caddyfile, `watch.sh`, `check.sh`, the guide | 3 | `deploy/prove/run.sh`: a signed request gets past the staff check and ends at a provider that is away; `ws_ops` cannot read an account | 450 |
| 5 | **Done:** the version in the programs, the table, `GET /ops/programs` | Nothing | Postgres; two programs with different versions | 400 |
| 6 | **Done:** the versions in the admin app | 5 | Component tests, the browser suite | 250 |
| 7 | **Done:** the metrics in `ws-hetzner`, which reads them as bytes from a stranger, and `GET /ops/servers/{id}/load` | Nothing | A double on 127.0.0.1 | 450 |
| 8 | **Done:** the load in the admin app | 7 | Component tests, the browser suite | 250 |

Together about 2300 lines. **Before the hub opens: 1 and 2.** Then 3 to 6. Steps 7 and 8 are built before the first server, from the provider's reference alone. What no real answer has confirmed stands in section 9.

Only if question 1 is answered with no: a server for `ws-ops` in `infra/` (200 lines), the second operator in the service (450) and in the admin app (350).

## 9. What waits for a real server

- Whether a reading token gets every GET we use, and 403 for the reboot of server 0.
- Whether a graceful reboot works at all with our Ubuntu, and how long it takes. The provider only sends a signal that the system has to act on [R].
- What the metrics look like for a new server, one that is off, and at the start of an hour. A gap and `NaN` end in a sentence today; if an off server gets zeros, they show as numbers, beside a sentence that the server is off.
- Whether 100 percent of processor is one core, as the reference says, and whether the traffic counts the private network. Compare the page with `top` and the console once a server is busy.
- Whether `tofu plan` runs with a reading token. Then a weekly look for changes nobody made needs no other one.
- How long the change to a larger server takes.
- Whether the role "Restricted" can open the rescue system.

## 10. Questions for the owner

1. **May the first version only show the servers, and change nothing?** Yes, the owner said on 28 December 2026. The button would not help when the hub hangs, and its token could read and delete everything. This narrows your earlier decision that the servers are run from the admin app.
2. **Do both people get root on the servers, a console login with two-factor authentication, and the offline keys?** Recommendation: yes, before the hub opens. Otherwise nobody can help when one of them is away.
3. **Do we make a new writing token for each change, and delete it afterwards?** Recommendation: yes. It costs two minutes each time.
4. **Do we enter the provider's invoice by hand, once a month?** Recommendation: yes. The provider offers no other way that is exact.
5. **If somebody operates the platform later without being an owner: is a second person needed for a reboot of the hub or the database, and does a new key wait seven days?** Recommendation: yes to both, together with the first action.

## 11. Revisit when

- Somebody who is not an owner is to operate the platform.
- Hetzner offers tokens with fewer rights, or invoices through its API.
- A transcoder is added or taken away more than once a month, or a second hub runs.
- More than two people apply changes to `infra/`.
