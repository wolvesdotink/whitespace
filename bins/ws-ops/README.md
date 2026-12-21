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

The service links the staff module and checks each request with its verifier, against the hub's database and for the hub's audience, the key id of the hub root key. So the members, roles, keys, replay records and replay clock are the hub's: a role taken or a member revoked at the hub holds for the next request here, and there is no second copy of staff to drift. The service runs no migrations. At start it checks that the staff schema is at the version this binary knows, and stops with a sentence that says to start the hub of the same version first if it is not. Its database login needs to read the staff schema and `ws_core.schema_migrations`, and write the staff replay records and clock; it needs nothing else.

A staff request signs the audience, the method, the path, the query and the body, but not the service. The prefix `/ops/` is reserved for this service: the hub has no route under it and the service no route outside it, and a test of this crate fails if `api/openapi.json` gains a path there. A request signed for one of the two names a path the other does not serve, and both accept a request only once, in the same replay records, so a request is accepted at most once, at one of them.

Reading the list writes no staff log entry. The log records changes, and reads of people's data; a list of servers is neither. The service puts no staff log into its state, so a later route that tries to log fails until a change adds one.

## What protects the provider's budget

The provider allows 3600 requests an hour for the whole project. An unsigned or refused caller costs no call to the provider: the staff check runs first. Behind it, the service asks the provider one read at a time, in a task of its own that a caller who hangs up does not cancel, and the outcome of a read, a list or a failure, serves every caller who passed the staff check for the next 60 seconds. So an answer is at most 60 seconds old, and every caller gets what they could have asked for themselves. A read is at most two calls (a list that changed is read once more) of at most 20 pages each, so a signed operator, or a stolen operator key, costs at most 2400 requests an hour, and a project on one page, as `infra/` declares, at most 120. A stolen key still costs a database read and a signature check per request; the proxy in front bounds requests by address.

## A browser of the admin app

With `WS_OPS_ADMIN_ORIGIN` set, a page of that origin, and of no other, may call the service: a preflight gets `GET` and the request headers a signed request carries (`whitespace-signature`, `content-type`) with a lifetime of two hours, and every answer to that origin carries `Access-Control-Allow-Origin` with it and exposes `Date`, `Retry-After` and `WWW-Authenticate`. Answers to another origin carry none of these. The admin app's content security policy names the hub alone today, so it cannot call the service until a change adds its origin to `connect-src`. Every answer carries `Cache-Control: no-store`.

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
- **The staff check against the hub's database.** Rejected: asking the hub over HTTP who signed, which would let the hub act as any operator and make the service depend on the hub being up; a grant of roles the hub signs, which the plan named before, with the same power for the hub and a revocation that holds only once the grant ends; a staff table of the service's own, which would be a second owner of the same state.
- **One installer more for the staff verifier.** `AGENTS.md` and `crates/ws-app/tests/module_boundaries.rs` let the hub and `ws-ops` install it. What the rule protects stands: no module installs a verifier, so no module can make the caller the staff log takes as its actor.
- **A reserved prefix, not an audience of its own.** Rejected: an audience for the service, which would need an identity key for it and a change to the protocol and to every client; the prefix and the shared replay records keep the two apart with neither.
- **One status for every failure of the provider, 502.** The service stands in front of the provider as a gateway. Rejected: 503, which a proxy or a load balancer reads as the service itself being down; a status per failure, which a screen would have to map back to the same few sentences.
- **A list that changed is read once more at once.** The crate names reading again as the answer, and a screen could do no better than the service. Rejected: answering `servers_changed` at the first change, which sends every operator to press again.
- **Failures are kept for 60 seconds as lists are.** A provider that is down or out of budget is not asked again for each caller. Rejected: keeping lists alone, which lets a stolen key spend the budget while the provider fails.
- **The provider's base is a seam for tests, not a setting.** `state` takes a built client; the binary builds it for `https://api.hetzner.cloud/v1` and nothing else, and the tests for a stand-in on 127.0.0.1. Rejected: a setting, which a mistake in the settings could point at a host that would then receive the token.
- **The token from a file.** Rejected: an environment variable, which a process listing or a crash report can show.
- **No problem codes in the client yet.** `packages/api-client/src/errors.ts` lists the codes of routes a client calls, held to the Rust sources by its test. No client calls this route yet; the change that adds the admin app's view adds the codes, read from `Code::as_str` in `src/lib.rs`. Rejected: adding them now, a list nothing reads.

## Dependencies

No crate from outside the tree. `tower-http` gains its `cors` feature for the answers to the admin app's origin; `ws-hetzner` reads the servers; `ws-staff` verifies and holds the staff schema's migrations; `ws-directory` reads the hub root key; `ws-app` reads the settings, opens the pool and sets up logging, as for the hub; `zeroize` wipes the buffer the token was read into.

## Not here

Each is a later change: the admin app's view and the generated client; volumes, prices, metrics and versions; any action at the provider and a second operator confirming one; the deployment (a unit, a container, `infra/`); metrics and tracing of the service beyond the log lines it writes; a rate limit per address inside the service.
