# ws-ops

The operations service. It holds the API token of the platform's Hetzner Cloud project, which the hub never holds and no browser sees, and answers operators: step 2 of "Infrastructure in the admin app" in [docs/PLAN.md](../../docs/PLAN.md). It has one route so far, and changes nothing at the provider.

## The route

`GET /ops/servers` takes a [staff request](../../docs/protocol/staff.md) whose signer holds `operate_infrastructure`, which operators and owners hold. It answers 200 with the project's servers by rising id: the provider's id, the name, the status (`running`, `initializing`, `starting`, `stopping`, `off`, `deleting`, `migrating`, `rebuilding`, `unknown`, or `unrecognised` for a status this version does not know), the server type's name with its cores, memory and disk in GB, the location's name and country, when it was created in seconds since the Unix epoch, and the labels `service` and `role` that `infra/servers.tf` sets, each null when the server has none.

```json
{"servers": [{"id": 4711, "name": "example-hub-1", "status": "running",
              "server_type": "cpx22", "cores": 2, "memory_gb": 4.0, "disk_gb": 80,
              "location": "fsn1", "country": "DE", "created": 1793611800,
              "service": "example", "role": "hub"}]}
```

A refused staff request gets what the hub answers: 401 `not_staff`, `not_yet_valid`, `expired` or `replayed`, and 403 `missing_permission`. When the provider gives no list, the answer is 502 with `Retry-After` and one of these codes:

- `token_refused`: the provider refused the token, or the token may not read servers. An owner puts a new token into the token file and restarts the service.
- `provider_rate_limited`: the project's request budget at the provider is spent.
- `provider_unavailable`: the provider cannot be reached, did not answer in time, refused a trusted connection, or is down or in maintenance.
- `provider_answer_unusable`: the answer is too large, has too many pages, has a status the service does not expect, or is malformed. Reading again is unlikely to help.
- `servers_changed`: the list changed while it was read, twice in a row.

`Retry-After` says when the service will ask the provider again, or when the provider's budget is full again if that is later. Nothing of the provider's answer reaches the caller but the list and the code, and the log line of a failure names the kind of failure alone. [api/ops.openapi.json](../../api/ops.openapi.json) is the API document: `ws-ops --print-openapi` prints it, and a test fails when the two differ.

## How a staff request is checked

The service links the staff module and checks each request with its verifier, against the hub's database and for the hub's audience, the key id of the hub root key. So the members, roles, keys, replay records and replay clock are the hub's: a role taken or a member revoked at the hub holds for the next request here, and there is no second copy of staff to drift. The service runs no migrations. At start it checks that the staff schema is at the version this binary knows, and stops with a sentence that says to start the hub of the same version first if it is not. It checks only at start, so a hub that migrates the staff schema under a running service can break it. The two are therefore deployed together: a deployment that changes the staff schema stops `ws-ops`, starts the new hub, which migrates, and then starts the `ws-ops` of the same version, which checks the schema again.

The service's clock matters. The verifier checks a request's time against the clock of the host the service runs on, five minutes either way, and accepting the request then raises the hub's staff clock to that host's time if it is later. The staff clock never goes back. So a service host whose clock runs some seconds ahead moves the hub's staff clock as far ahead, and until real time catches up, the hub refuses a staff request as `expired` once its time is more than five minutes, less those seconds, behind. A host ahead by more than five minutes refuses, itself, every request whose signer's clock is right, and moves the hub's clock only for a signer whose clock is as far ahead. Both hosts keep their clocks synchronised.

A staff request signs the audience, the method, the path, the query and the body, but not the service. The prefix `/ops/` is reserved for this service: the hub has no route under it and the service no route outside it, and a test of this crate fails if `api/openapi.json` gains a path there. A request signed for one of the two names a path the other does not serve, and both accept a request only once, in the same replay records, so a request is accepted at most once, at one of them.

Reading the list writes no staff log entry. The log records changes, and reads of people's data; a list of servers is neither. The service puts no staff log into its state, so a later route that tries to log fails until a change adds one.

## The database login

Never give the service the hub's login. That login owns the staff schema, so a taken-over service that held it could enrol staff, give roles and write the staff log. Give the service a login of its own with these rights and no other. A run of the check against the staff schema showed that it needs each of them:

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
```

With these rights a taken-over service cannot enrol a member, add or revoke a key, change a role, read or write the staff log, or read anything outside the staff schema but the table of applied migrations and what the database grants every login. It reads who is staff, their roles and their public keys. It can still:

- push the staff clock ahead. The clock never goes back, so every staff request at the hub, the owners' too, is then refused as `expired` until someone with a login that may write the clock sets it back. Pushed ahead by less than five minutes, requests are still accepted, and staff log entries, enrolments and revocations carry times in the future.
- delete replay records, so that a staff request someone captured can be accepted again at the hub within five minutes of its time.
- write replay records: these refuse the requests whose nonces it knows. Records it writes with an expiry far ahead are never deleted, so it can fill the disk of the database the whole hub runs on, and so stop every route of the hub, not only staff requests. Temporary tables, which Postgres lets every login make unless that right is taken from `PUBLIC`, fill the same disk.
- hold every connection its login may open. Without the `CONNECTION LIMIT` above that is every connection of the server, and the hub then cannot open one for any route. The limit binds a taken-over service; a setting of the role, such as a statement timeout, does not, because the service can set it back.
- hold the clock's row, a key's row, a member's row or the table of replay records in a transaction it does not end, so that staff requests at the hub, and an owner's revocation of that key or member, wait until that transaction ends or someone ends its connection.
- change when a key or a member was enrolled, which `GET /staff/members` shows. The admin app shows that time beside a key's short id when an owner picks a key to revoke, so a changed time can mislead about which key is which; the short id still tells them apart.

## Two designs for the staff check

The service checks each staff request against the hub's database, because that is the smaller change and keeps one staff state. The plan named another design: the hub signs a short-lived grant of a staff member's roles, and the service verifies the grant and the request and needs no database. The choice is the owner's and still open, as open question 9 in [docs/PLAN.md](../../docs/PLAN.md).

| | Check against the hub's database (built) | Grant the hub signs |
| --- | --- | --- |
| A taken-over hub | Can enrol a member with a key it holds, and list the servers as an operator | Can sign a grant for a key it holds, and list the servers as an operator |
| A taken-over service | Holds the token. With the login above, it can make the hub refuse or hold every staff request, let captured ones be accepted again there, and fill the disk of the hub's database, which stops the whole hub | Holds the token. It holds no login to the hub's database, so it can do nothing to the hub |
| The hub down, its database up | Works | Works until the grants already issued end, then refuses |
| The hub's database down | Refuses every request | Works until the grants already issued end; the hub issues none |
| A role taken or a member revoked | Holds for the next request | Holds here once the grant ends |
| What it costs | Built: a database login, one installer more for the staff verifier, the two deployed together | A signing key of the hub for grants, a route that issues them, replay records of the service's own, a client that fetches a grant before it calls, and a section of the protocol |

## What protects the provider's budget

The provider allows 3600 requests an hour for the whole project. An unsigned or refused caller costs no call to the provider: the staff check runs first. Behind it, the service asks the provider one read at a time, in a task of its own that a caller who hangs up does not cancel, and the outcome of a read, a list or a failure, serves every caller who passed the staff check for the next 60 seconds. So an answer is at most 60 seconds old, and every caller gets what they could have asked for themselves. A read is at most two calls (a list that changed is read once more) of at most 20 pages each, so a signed operator, or a stolen operator key, costs at most 2400 requests an hour, and a project on one page, as `infra/` declares, at most 120. A stolen key still costs a database read and a signature check per request; the proxy in front bounds requests by address.

## A browser of the admin app

With `WS_OPS_ADMIN_ORIGIN` set, a page of that origin, and of no other, may call the service: a preflight gets `GET` and the request headers a signed request carries (`whitespace-signature`, `content-type`) with a lifetime of two hours, and every answer to that origin carries `Access-Control-Allow-Origin` with it and exposes `Date`, `Retry-After` and `WWW-Authenticate`. Answers to another origin carry none of these. The admin app's export adds the service's origin to `connect-src` when its build names the service (`EXPO_PUBLIC_OPS_URL`, see [apps/admin/README.md](../../apps/admin/README.md)). Every answer carries `Cache-Control: no-store`.

## Settings

Read once at start. `ws-ops` stops with a sentence that names the setting if one is missing or wrong.

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | required | The hub's Postgres |
| `WS_DATABASE_POOL_SIZE` | 10 | Maximum pool connections, 1 to 1000 |
| `WS_LOG_FORMAT` | `text` | `text` or `json` |
| `RUST_LOG` | `info` | Log filter in `tracing-subscriber` syntax |
| `WS_HUB_ROOT_KEY_FILE` | required | The hub root public key, the hub's own file: its key id is the audience of staff requests |
| `WS_OPS_HETZNER_TOKEN_FILE` | required | A file that holds the project's API token and nothing else; carriage returns and line feeds at its end are dropped, nothing else is trimmed, and a token with a space or a tab stops the start |
| `WS_OPS_ADDR` | `127.0.0.1:8090` | The address to listen on |
| `WS_OPS_ADMIN_ORIGIN` | none | The origin of the admin app, such as `https://admin.example.org`; unset, no browser page may call the service |

The token file should be readable by the service's user alone; the service does not check its permissions. The token is read once and kept in the provider client, whose `Debug` does not print it. The file's content reaches no error message, log line or answer. The service listens on the loopback address by default: a deployment puts a reverse proxy in front that ends TLS and bounds requests per address, as for the hub. The service trusts no part of that: a request counts by its signature alone.

## Decisions

- **A binary of its own.** The token lives in a process the hub is not, so a fault in the hub does not hand out the token. Rejected: a module of the hub, which would put the token into the hub's memory.
- **The staff check against the hub's database, for now.** "Two designs for the staff check" compares it with a grant the hub signs; the owner chooses. Rejected in either case: asking the hub over HTTP who signed each request, which adds a call to the hub to every request and makes every request depend on the hub being up; a staff table of the service's own, which would be a second owner of the same state.
- **One installer more for the staff verifier.** `AGENTS.md` and `crates/ws-app/tests/module_boundaries.rs` let the hub and `ws-ops` install it. What the rule protects stands: no module installs a verifier, so no module can make the caller the staff log takes as its actor.
- **A reserved prefix, not an audience of its own.** Rejected: an audience for the service, which would need an identity key for it and a change to the protocol and to every client; the prefix and the shared replay records keep the two apart with neither.
- **One status for every failure of the provider, 502.** The service stands in front of the provider as a gateway. Rejected: 503, which a proxy or a load balancer reads as the service itself being down; a status per failure, which a screen would have to map back to the same few sentences.
- **A list that changed is read once more at once.** The crate names reading again as the answer, and a screen could do no better than the service. Rejected: answering `servers_changed` at the first change, which sends every operator to press again.
- **Failures are kept for 60 seconds as lists are.** A provider that is down or out of budget is not asked again for each caller. Rejected: keeping lists alone, which lets a stolen key spend the budget while the provider fails.
- **The provider's base is a seam for tests, not a setting.** `state` takes a built client; the binary builds it for `https://api.hetzner.cloud/v1` and nothing else, and the tests for a stand-in on 127.0.0.1. Rejected: a setting, which a mistake in the settings could point at a host that would then receive the token.
- **The token from a file.** Rejected: an environment variable, which a process listing or a crash report can show.
- **The client's types from this document.** `packages/api-client` renders `api/ops.openapi.json` into a file of its own beside the hub's and lists the codes of `Code::as_str` in `opsProblemCodes`; its tests fail when either drifts. The admin app's Infrastructure section reads the route through it.

## The service in tests

`examples/test_ops.rs` runs the router for the admin app's browser test: on the test hub's database, for the audience of its root key, so the hub's staff are the service's, and with a stand-in for the provider on 127.0.0.1 that lists one server with the labels `infra/` sets and one without. It prints its address as a line of JSON and stops when stdin closes. No real token, and no request to the provider's address.

## Dependencies

No crate from outside the tree. `tower-http` gains its `cors` feature for the answers to the admin app's origin; `ws-hetzner` reads the servers; `ws-staff` verifies and holds the staff schema's migrations; `ws-directory` reads the hub root key; `ws-app` reads the settings, opens the pool and sets up logging, as for the hub; `zeroize` wipes the buffer the token was read into.

## Not here

Each is a later change: volumes, prices, metrics and versions; any action at the provider and a second operator confirming one; the deployment (a unit, a container, `infra/`); metrics and tracing of the service beyond the log lines it writes; a rate limit per address inside the service.
