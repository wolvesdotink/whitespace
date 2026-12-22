# ws-ops

The operations service. It holds the API token of the platform's Hetzner Cloud project, which the hub never holds and no browser sees, and answers operators: step 2 of "Infrastructure in the admin app" in [docs/PLAN.md](../../docs/PLAN.md). It has four routes: one lists the servers, one lists the volumes, one asks the provider to reboot a server, the first of the plan's safe actions, and one reads how such a reboot stands.

## The list

`GET /ops/servers` takes a [staff request](../../docs/protocol/staff.md) whose signer holds `operate_infrastructure`, which operators and owners hold. It answers 200 with the project's servers by rising id: the provider's id, the name, the status (`running`, `initializing`, `starting`, `stopping`, `off`, `deleting`, `migrating`, `rebuilding`, `unknown`, or `unrecognised` for a status this version does not know), the server type's name with its cores, memory and disk in GB, the location's name and country, when it was created in seconds since the Unix epoch, and the labels `service` and `role` that `infra/servers.tf` sets, each null when the server has none.

```json
{"servers": [{"id": 4711, "name": "example-hub-1", "status": "running",
              "server_type": "cpx22", "cores": 2, "memory_gb": 4.0, "disk_gb": 80,
              "location": "fsn1", "country": "DE", "created": 1793611800,
              "service": "example", "role": "hub"}]}
```

A refused staff request gets what the hub answers: 401 `not_staff`, `not_yet_valid`, `expired` or `replayed`, and 403 `missing_permission`. When the provider gives no list, the answer is 502 with `Retry-After` and one of these codes:

- `token_refused`: the provider refused the token, or the token may not read the list. An owner puts a new token into the token file and restarts the service.
- `provider_rate_limited`: the project's request budget at the provider is spent.
- `provider_unavailable`: the provider cannot be reached, did not answer in time, refused a trusted connection, or is down or in maintenance.
- `provider_answer_unusable`: the answer is too large, has too many pages, has a status the service does not expect, or is malformed. Reading again is unlikely to help.
- `servers_changed`: the list changed while it was read, twice in a row.

`Retry-After` says when the service will ask the provider again, or when the provider's budget is full again if that is later. Nothing of the provider's answer reaches the caller but the list and the code, and the log line of a failure names the kind of failure alone. Reading the list writes no staff log entry: the log records changes, and reads of people's data, and a list of servers is neither.

## The volumes

`GET /ops/volumes` takes a [staff request](../../docs/protocol/staff.md) whose signer holds `operate_infrastructure`. It answers 200 with the project's volumes by rising id: the provider's id, the name, the status (`available`, `creating`, or `unrecognised` for a status this version does not know), the size in GB, the location's name and country, when it was created in seconds since the Unix epoch, the server it is attached to or null, whether it is protected against deletion, and the labels `service` and `role` that `infra/servers.tf` sets on the volume it declares, each null when the volume has none.

```json
{"volumes": [{"id": 200, "name": "example-database-data", "status": "available",
              "size_gb": 50, "location": "fsn1", "country": "DE", "created": 1793611800,
              "server": 4711, "protected": true,
              "service": "example", "role": "database"}]}
```

A refused staff request gets the same answer as for the servers' list. When the provider gives no list, the answer is 502 with `Retry-After` and the codes of the servers' list: `token_refused`, `provider_rate_limited`, `provider_unavailable`, `provider_answer_unusable`, or `servers_changed` when the list changed while it was read, twice in a row. The code is `servers_changed`, not a code of its own, because a client does the same thing with either: retry. Nothing of the provider's answer reaches the caller but the list and the code, and the log line of a failure names the kind of failure alone. Reading the list writes no staff log entry: the log records changes, and reads of people's data, and a list of volumes is neither.

## Rebooting a server

`POST /ops/servers/{id}/reboot` takes a staff request whose signer holds `operate_infrastructure`, with an empty body, and names one server by the provider's id, as the list gives it. The service asks the provider to reboot that server gracefully: the provider sends the server an ACPI request, and the server's operating system must act on it, or the server does not reboot. Once the provider has accepted, the answer is 202 with the provider's id of the action and the action's status at that moment (`running`, `success`, `error`, or `unrecognised` for a status this version does not know):

```json
{"action_id": 13, "status": "running"}
```

The service does not wait for the reboot to end; "How a reboot ended" below reads it by the action's id. Meanwhile the list shows the server `stopping`, `starting` and `running` again, at most 60 seconds late.

**Which servers.** Only one the list shows, with a label `service`. The service reads the list as `GET /ops/servers` does, from the same kept read, so the check usually costs the provider no request. An id the list does not hold gets 404 `server_not_found`; a server without a label `service`, which nobody declared in `infra/`, gets 409 `server_not_declared`. Neither asks the provider or writes a log entry. Today one operator's request is enough. The plan asks that once there are two operators, a second one confirm each action that interrupts service; that is a later change.

**Asking again.** The replay protection of staff requests refuses the same signed request twice. A client whose answer was lost signs a new request, though, and two operators can ask at the same moment. Neither reboots the server twice: the service asks the provider for one reboot at a time, keeps each server's accepted reboot for five minutes, and answers every request for that server in that time with the same action, without asking the provider and without a log entry. So a client can always say that the provider accepted a reboot of the server, and name the action. Five minutes is longer than a kept list lives (60 seconds), so the list an operator reads after a reboot was read after the reboot was asked for. When the provider itself refuses because an action already runs on the server (its `locked`), or the server is protected or unavailable, the answer is 409 `server_busy`, and the list's status shows what the server is doing.

**Refusals.** The staff refusals as for the list. 404 `server_not_found` also when the provider has no server with the id, which happens when it was deleted since the list was read. 409 `server_not_declared` and `server_busy`. 502 with a code of the list when the list cannot be read, and when the provider accepts no reboot: `token_refused`, `token_read_only` (the token may only read; the list keeps working), `provider_rate_limited`, `provider_unavailable` or `provider_answer_unusable`. A refusal of the provider is kept for 60 seconds for that server, as a failed read is, and answered again in that time; `Retry-After` says when the service will ask the provider again, or when the provider's budget is full again if that is later. After `provider_unavailable` or `provider_answer_unusable` the provider may still have accepted the reboot: the list's status shows it. The service keeps such an outcome for five minutes, as an accepted reboot, unless no trusted connection came about, so that asking again does not reboot the server a second time. Nothing of the provider's answer reaches the caller but the action's id and status and the code, and the log line of a failure names the kind of failure alone.

**The staff log.** Each request the service passes on to the provider writes one entry, `server_reboot`, whose actor is the signer and whose resource is the server's id as 8 bytes big endian (the log route answers it in hex), never a name, an address or a label. The staff module's `Log` writes it, on a transaction of its own that commits before the provider is asked, so no reboot happens without an entry. The entry records that the service asked, not that the server rebooted: when the provider then refuses or does not answer, the entry stays as it is, and nothing is added. A request refused before the provider is asked (no permission, an unknown or undeclared server) writes no entry, as at the hub's staff routes, and neither does an answer from a kept outcome.

## How a reboot ended

`GET /ops/servers/{id}/reboot/{action_id}` takes a staff request whose signer holds `operate_infrastructure`, and names the server by the provider's id, as the list gives it, and the action by the provider's id, as the reboot's 202 gave it. It answers 200 with the action's id, its status, and for `error` the provider's fixed code for machines, such as `action_failed`, if it is 1 to 64 of `a` to `z`, `0` to `9` and `_`, and null otherwise:

```json
{"action_id": 13, "status": "error", "error_code": "action_failed"}
```

`running` means the action has not ended; `success` and `error` say how it ended, and an ended action does not change. The answer holds no time, progress or resource: an operator acts on whether the reboot ended and how, and the list shows what the server does now. The provider's message for humans never leaves `ws-hetzner`.

**Which actions.** Only a reboot of a server the service would reboot. The server must be one the list shows with a label `service`, which the service checks against the kept list before it asks the provider; and the provider's answer must name the command `reboot_server` with that server as its one resource. Anything else gets 404 `action_not_found`, as an id the provider does not know does: an action of another server, of another resource or another command, a server the list does not hold or holds without a label `service`, an id that is not a number. So the route tells nothing about what else runs in the project. A reboot of a declared server that someone started in the provider's console passes: it is one the service could have asked for.

**Asking again.** The service reads one action at a time and keeps each declared server's last read, with its action id, for 60 seconds, as it keeps a list. In that time a read of the same action gets the kept answer, a failure of the provider too, and the provider is not asked; a read of another action of that server gets 429 `read_too_soon`, with `Retry-After` until the kept read ends. So a client that polls sees the end of a reboot at most 60 seconds late.

**Refusals.** The staff refusals as for the list. 404 `action_not_found` and 429 `read_too_soon` as above. 502 with `Retry-After` and a code of the list when the list cannot be read, or the provider gives no usable answer to the read: `token_refused` (also when the token may not read actions, which the provider's reference does not settle), `provider_rate_limited`, `provider_unavailable` or `provider_answer_unusable`.

**The staff log.** A read writes no entry, as the list writes none: it changes nothing, and an action's status is no one's data.

[api/ops.openapi.json](../../api/ops.openapi.json) is the API document: `ws-ops --print-openapi` prints it, and a test fails when the two differ.

## How a staff request is checked

The service links the staff module and checks each request with its verifier, against the hub's database and for the hub's audience, the key id of the hub root key. So the members, roles, keys, replay records and replay clock are the hub's: a role taken or a member revoked at the hub holds for the next request here, and there is no second copy of staff to drift. The service runs no migrations. At start it checks that the staff schema is at the version this binary knows, and stops with a sentence that says to start the hub of the same version first if it is not. It checks only at start, so a hub that migrates the staff schema under a running service can break it. The two are therefore deployed together: a deployment that changes the staff schema stops `ws-ops`, starts the new hub, which migrates, and then starts the `ws-ops` of the same version, which checks the schema again.

The service's clock matters. The verifier checks a request's time against the clock of the host the service runs on, five minutes either way, and accepting the request then raises the hub's staff clock to that host's time if it is later. The staff clock never goes back. So a service host whose clock runs some seconds ahead moves the hub's staff clock as far ahead, and until real time catches up, the hub refuses a staff request as `expired` once its time is more than five minutes, less those seconds, behind. A host ahead by more than five minutes refuses, itself, every request whose signer's clock is right, and moves the hub's clock only for a signer whose clock is as far ahead. Both hosts keep their clocks synchronised.

A staff request signs the audience, the method, the path, the query and the body, but not the service. The prefix `/ops/` is reserved for this service: the hub has no route under it and the service no route outside it, and a test of this crate fails if `api/openapi.json` gains a path there. A request signed for one of the two names a path the other does not serve, and both accept a request only once, in the same replay records, so a request is accepted at most once, at one of them.

## The database login

Never give the service the hub's login. That login owns the staff schema, so a taken-over service that held it could enrol staff, give roles and rewrite the staff log. Give the service a login of its own with these rights and no other. Runs of the check and of a reboot against the staff schema showed that it needs each of them:

```sql
-- The limit is the service's pool size (`WS_DATABASE_POOL_SIZE`, 10 by default)
-- and a margin. The server enforces it, also against a taken-over service.
CREATE ROLE ws_ops LOGIN CONNECTION LIMIT 12;
GRANT USAGE ON SCHEMA staff, ws_core TO ws_ops;
GRANT SELECT ON ws_core.schema_migrations TO ws_ops;
GRANT SELECT ON staff.members, staff.keys, staff.roles, staff.clock, staff.replay_records TO ws_ops;
GRANT UPDATE (value) ON staff.clock TO ws_ops;
GRANT INSERT, DELETE ON staff.replay_records TO ws_ops;
-- Accepting a request locks the key's row and shares its member's row,
-- which Postgres allows only with UPDATE on a column of each table.
GRANT UPDATE (enrolled_at) ON staff.keys, staff.members TO ws_ops;
-- The entry of a reboot. Writing one takes the log's lock in EXCLUSIVE
-- mode, which Postgres allows only with UPDATE, DELETE or TRUNCATE on the
-- whole table, not on a column; the log's triggers refuse all three.
GRANT SELECT, INSERT, UPDATE ON staff.log TO ws_ops;
```

With these rights a taken-over service cannot enrol a member, add or revoke a key, change a role, change or delete an entry of the staff log, or read anything outside the staff schema but the table of applied migrations and what the database grants every login. It reads who is staff, their roles and their public keys, and the staff log, which holds staff ids, actions, the ids of keys, cases and servers, and times, but no content. It can still:

- push the staff clock ahead. The clock never goes back, so every staff request at the hub, the owners' too, is then refused as `expired` until someone with a login that may write the clock sets it back. Pushed ahead by less than five minutes, requests are still accepted, and staff log entries, enrolments and revocations carry times in the future.
- delete replay records, so that a staff request someone captured can be accepted again at the hub within five minutes of its time.
- write replay records: these refuse the requests whose nonces it knows. Records it writes with an expiry far ahead are never deleted, so it can fill the disk of the database the whole hub runs on, and so stop every route of the hub, not only staff requests. Temporary tables, which Postgres lets every login make unless that right is taken from `PUBLIC`, fill the same disk.
- hold every connection its login may open. Without the `CONNECTION LIMIT` above that is every connection of the server, and the hub then cannot open one for any route. The limit binds a taken-over service; a setting of the role, such as a statement timeout, does not, because the service can set it back.
- hold the clock's row, a key's row, a member's row or the table of replay records in a transaction it does not end, so that staff requests at the hub, and an owner's revocation of that key or member, wait until that transaction ends or someone ends its connection.
- write entries to the staff log with any actor, action and resource, in a chain that fits, so they read as genuine. An entry written through `Log` checks its actor; an `INSERT` of its own does not.
- hold the log's lock in a transaction it does not end, so that every staff action at the hub, a change of staff or a moderator's read or decision, waits until that transaction ends or someone ends its connection.
- change when a key or a member was enrolled, which `GET /staff/members` shows. The admin app shows that time beside a key's short id when an owner picks a key to revoke, so a changed time can mislead about which key is which; the short id still tells them apart.

## Two designs for the staff check

The service checks each staff request against the hub's database, because that is the smaller change and keeps one staff state. The plan named another design: the hub signs a short-lived grant of a staff member's roles, and the service verifies the grant and the request and needs no database. The choice is the owner's and still open, as open question 9 in [docs/PLAN.md](../../docs/PLAN.md).

| | Check against the hub's database (built) | Grant the hub signs |
| --- | --- | --- |
| A taken-over hub | Can enrol a member with a key it holds, and list and reboot the servers as an operator | Can sign a grant for a key it holds, and list and reboot the servers as an operator |
| A taken-over service | Holds the token. With the login above, it can make the hub refuse or hold every staff request, let captured ones be accepted again there, fill the disk of the hub's database, which stops the whole hub, read the staff log, write entries to it that read as genuine, and hold the log's lock so that every staff change and every moderator's decision at the hub waits | Holds the token. It holds no login to the hub's database, so it can do nothing to the hub |
| The hub down, its database up | Works | Works until the grants already issued end, then refuses |
| The hub's database down | Refuses every request | Works until the grants already issued end; the hub issues none |
| A role taken or a member revoked | Holds for the next request | Holds here once the grant ends |
| What it costs | Built: a database login, one installer more for the staff verifier, the two deployed together | A signing key of the hub for grants, a route that issues them, replay records of the service's own, a client that fetches a grant before it calls, and a section of the protocol. The service then cannot write the staff log entry of a reboot itself: a route at the hub that writes it for the service, or no entry |

## What protects the provider's budget

The provider allows 3600 requests an hour for the whole project. An unsigned or refused caller costs no call to the provider: the staff check runs first. Behind it, the service asks the provider one read at a time per list, in a task of its own that a caller who hangs up does not cancel, and the outcome of a read, a list or a failure, serves every caller who passed the staff check for the next `FRESH_FOR` (60) seconds. Each list (servers, volumes) is kept on its own. So an answer is at most 60 seconds old, and every caller gets what they could have asked for themselves. A read is at most two calls (a list that changed is read once more) of at most `MAX_PAGES` (20) pages each, so a signed operator, or a stolen operator key, costs at most 2400 requests an hour for each list, and a project on one page, as `infra/` declares, at most 120 each. A stolen key still costs a database read and a signature check per request; the proxy in front bounds requests by address.

A reboot is one request to the provider. The service makes one at a time and keeps each server's outcome, an accepted reboot or one whose outcome it does not know for `REBOOT_HOLD` (300) seconds and a refusal for `FRESH_FOR` (60) seconds, and only a declared server the list shows reaches the provider. So a signed operator, or a stolen operator key, costs at most one request per declared server a minute on top of the reads: 420 an hour for the seven servers of `infra/`'s default maximums (hub 3, worker 2, reviewer 1, database 1); a larger pool raises it. A read of a reboot is one request to the provider, at most one per declared server a minute whichever action ids a caller names, and only for a declared server the list shows: 420 an hour for those seven servers. For a project on one page, as `infra/` declares, a signed operator or a stolen key costs at most 1080 requests an hour (120 servers + 120 volumes + 420 reboots + 420 reboot reads), far within the project's 3600. A project of many pages reaches the worst case: with `MAX_PAGES` pages per list the two reads alone cost up to 4800 requests an hour (2 lists, each at most 2 calls of 20 pages, 60 times), and with the reboots and their reads the total can reach 5640, above the project's 3600. The kept reads take one entry per declared server, a few hundred bytes each. What a stolen key can still do is reboot each declared server once every five minutes, the database server too, and so keep the platform down. Each reboot writes an entry that names the key's member, and an owner who revokes the member or the key stops it at the next request.

## A browser of the admin app

With `WS_OPS_ADMIN_ORIGIN` set, a page of that origin, and of no other, may call the service: a preflight gets `GET` and `POST` and the request headers a signed request carries (`whitespace-signature`, `content-type`) with a lifetime of two hours, and every answer to that origin carries `Access-Control-Allow-Origin` with it and exposes `Date`, `Retry-After` and `WWW-Authenticate`. Answers to another origin carry none of these. The admin app's export adds the service's origin to `connect-src` when its build names the service (`EXPO_PUBLIC_OPS_URL`, see [apps/admin/README.md](../../apps/admin/README.md)). Every answer carries `Cache-Control: no-store`.

## Settings

Read once at start. `ws-ops` stops with a sentence that names the setting if one is missing or wrong.

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | required | The hub's Postgres |
| `WS_DATABASE_POOL_SIZE` | 10 | Maximum pool connections, 1 to 1000 |
| `WS_LOG_FORMAT` | `text` | `text` or `json` |
| `RUST_LOG` | `info` | Log filter in `tracing-subscriber` syntax |
| `WS_HUB_ROOT_KEY_FILE` | required | The hub root public key, the hub's own file: its key id is the audience of staff requests |
| `WS_OPS_HETZNER_TOKEN_FILE` | required | A file that holds the project's API token and nothing else; carriage returns and line feeds at its end are dropped, nothing else is trimmed, and a token with a space or a tab stops the start. The token must be one that may read and write: with a token that may only read, the list works and a reboot gets 502 `token_read_only` |
| `WS_OPS_ADDR` | `127.0.0.1:8090` | The address to listen on |
| `WS_OPS_ADMIN_ORIGIN` | none | The origin of the admin app, such as `https://admin.example.org`; unset, no browser page may call the service |

A project's token may read, or read and write, and nothing finer, as far as this code assumes; no test against the provider shows it. A token that may write lets whoever holds it do everything the Cloud API allows in the project, not only the reboot the service offers: create servers at the project's cost, lift the delete protection of the database server and its volume and delete them, rebuild a server, reset its root password, take and delete snapshots, change firewalls and networks. The `prevent_destroy` of `infra/` binds OpenTofu alone. So a taken-over `ws-ops` is limited by the token alone, and the routes bound only an operator who goes through them.

The token file should be readable by the service's user alone; the service does not check its permissions. The token is read once and kept in the provider client, whose `Debug` does not print it. The file's content reaches no error message, log line or answer. The service listens on the loopback address by default: a deployment puts a reverse proxy in front that ends TLS and bounds requests per address, as for the hub. The service trusts no part of that: a request counts by its signature alone.

## Decisions

- **A binary of its own.** The token lives in a process the hub is not, so a fault in the hub does not hand out the token. Rejected: a module of the hub, which would put the token into the hub's memory.
- **The staff check against the hub's database, for now.** "Two designs for the staff check" compares it with a grant the hub signs; the owner chooses. Rejected in either case: asking the hub over HTTP who signed each request, which adds a call to the hub to every request and makes every request depend on the hub being up; a staff table of the service's own, which would be a second owner of the same state.
- **One installer more for the staff verifier.** `AGENTS.md` and `crates/ws-app/tests/module_boundaries.rs` let the hub and `ws-ops` install it. What the rule protects stands: no module installs a verifier, so no module can make the caller the staff log takes as its actor.
- **A reserved prefix, not an audience of its own.** Rejected: an audience for the service, which would need an identity key for it and a change to the protocol and to every client; the prefix and the shared replay records keep the two apart with neither.
- **One status for every failure of the provider, 502.** The service stands in front of the provider as a gateway. Rejected: 503, which a proxy or a load balancer reads as the service itself being down; a status per failure, which a screen would have to map back to the same few sentences. A refusal about the server and not the provider, `server_not_found` and `server_busy`, is 404 or 409, as the hub answers about its own resources.
- **A list that changed is read once more at once.** The crate names reading again as the answer, and a screen could do no better than the service. Rejected: answering `servers_changed` at the first change, which sends every operator to press again.
- **Failures are kept for 60 seconds as lists are.** A provider that is down or out of budget is not asked again for each caller. Rejected: keeping lists alone, which lets a stolen key spend the budget while the provider fails.
- **A list that changed is `servers_changed`, not a code of its own for volumes.** A client does the same with either: retry. Rejected: `volumes_changed`, which doubles the codes for no behavioural difference.
- **Each list shows every resource of its kind, and no read writes a staff log entry.** Both the servers list and the volumes list return all resources, declared and undeclared, so an operator sees that one exists; the labels tell which are declared. Neither read writes an entry: the log records changes, and reads of people's data, and a list of infrastructure is neither. Rejected for the lists: only declared resources, which hides an undeclared one from the operator. Rejected for the log: an entry per read, which fills the log with reads that change nothing.
- **The provider's base is a seam for tests, not a setting.** `state` takes a built client; the binary builds it for `https://api.hetzner.cloud/v1` and nothing else, and the tests for a stand-in on 127.0.0.1. Rejected: a setting, which a mistake in the settings could point at a host that would then receive the token.
- **The token from a file.** Rejected: an environment variable, which a process listing or a crash report can show.
- **The client's types from this document.** `packages/api-client` renders `api/ops.openapi.json` into a file of its own beside the hub's and lists the codes of `Code::as_str` in `opsProblemCodes`, those of `ActionCode::as_str` in `opsActionProblemCodes` and those of `ReadCode::as_str` in `opsReadProblemCodes`; its tests fail when any drifts. The admin app's Infrastructure section reads the list through it. The action codes and the read's codes have lists of their own so that a screen, which names a sentence for each code it knows, need not change before it offers the route.
- **One route per action, `POST /ops/servers/{id}/reboot`.** Each action is a verb under the server it acts on, so later actions are routes of their own, each with its log action, and the method says that it changes something. Rejected: `POST /ops/servers/{id}/actions` with the action in the body, one route behind every action whose kind the router does not see.
- **Only a server the list shows with a label `service`.** Rejected: any server of the project, which would let an operator interrupt a server nobody declared and the platform may not run; asking the provider without the list, which could not see the label and saves nothing, since the kept list serves.
- **Accepted reboots kept for five minutes, in the service.** Rejected: the provider's `locked` alone, which holds only while the action runs; the code does not know how long a graceful reboot's action runs, and a retry after it ends would reboot again. Rejected also: a refusal of its own for a repeat, which tells a client whose answer was lost less than the action it asked for. The outcome lives in memory, so a restart of the service forgets it, and the provider's `locked` is then the only guard.
- **The entry before the provider is asked.** So no reboot happens without one. Rejected: the entry after the provider accepts, which leaves a reboot without an entry when the database fails in between; a second entry for the provider's answer, a second action that still could not record a reboot the provider accepted without answering.
- **The staff log in the service.** It writes the entry through the staff module's `Log`, with the rights above. Rejected: asking the hub to write it, which makes every reboot depend on the hub and needs a route at the hub that takes entries from a service.
- **Which reboots a read serves, by the provider's answer and the list.** The service asks the provider and answers only a `reboot_server` of the one server the path names, which the list shows declared. Rejected: a record of the actions the service accepted, which a restart forgets unless it goes into a table, so an operator could not read a reboot asked for before the restart; the answer shows all the record would.
- **The server in the read's path.** `GET /ops/servers/{id}/reboot/{action_id}` sits beside the reboot it reads, the admin app holds both ids, and the service refuses a server it does not reboot before it asks the provider. Rejected: `GET /ops/actions/{id}`, which names any action of the project and leaves the service nothing to check before the provider's answer.
- **One read per server a minute, kept with its action id.** It bounds the provider's requests whatever ids a caller names, in one entry per declared server. Rejected: a short cache per action id, which a caller who names a new id each time passes, so it bounds nothing; keeping an ended action's answer for good, which saves the reads of a client that polls an action already ended but bounds no other read.
- **Another action of the same server within the minute is 429 `read_too_soon`.** Rejected: waiting until the minute ends, which holds a request open for up to a minute.
- **The provider's code of a failed action, not its message.** The code is fixed, for machines, and an operator can look it up; the message is text from strangers. Rejected: the status alone, which leaves an operator with `error` and nothing to look up.
- **One token that may write. The owner decides.** Rejected: two tokens, one that may only read for the list and one that may write for actions, which keeps the list when the second is withdrawn but narrows nothing a taken-over service can do, since it holds both; no action until the owner chooses, which needs no change: a token that may only read keeps the list and refuses every reboot with `token_read_only`.

## The service in tests

`examples/test_ops.rs` runs the router for the admin app's browser test: on the test hub's database, for the audience of its root key, so the hub's staff are the service's, and with a stand-in for the provider on 127.0.0.1 that lists one server with the labels `infra/` sets and one without, one volume attached to server 4711, the declared one of the stand-in, protected, with the labels `infra/` gives it, and accepts a reboot of the first server, which the admin app's browser test asks for from the Infrastructure section, as `running`. Every read of that action answers it ended in `success`, so a test reads both states without a clock. Rejected: a status that changes after some reads, which the service's kept read hides for a minute. It prints its address as a line of JSON and stops when stdin closes. No real token, and no request to the provider's address.

## Dependencies

No crate from outside the tree. `tower-http` gains its `cors` feature for the answers to the admin app's origin; `ws-hetzner` reads the servers and volumes, reboots a server and reads a reboot again; `ws-staff` verifies, writes the staff log and holds the staff schema's migrations; `ws-directory` reads the hub root key; `ws-app` reads the settings, opens the pool and sets up logging, as for the hub; `zeroize` wipes the buffer the token was read into.

## Not here

Each is a later change: prices, metrics and versions; any action on a volume (resize, attach, detach, protect, delete); snapshots and backups; a second operator confirming an action; every other action (reset, power off, shutdown, power on, restarting a service, growing or shrinking a pool) and any resource but a server and a volume; the deployment (a unit, a container, `infra/`); metrics and tracing of the service beyond the log lines it writes; a rate limit per address inside the service.
