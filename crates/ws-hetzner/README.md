# ws-hetzner

Reads which servers and volumes a Hetzner Cloud project has and how busy a server was over a day, asks the provider to reboot a server, and reads such a reboot again. It is the first part of the service `ws-ops` that "Infrastructure in the admin app" in [docs/PLAN.md](../../docs/PLAN.md) describes: `ws-ops` holds the project's API token, and neither the hub nor a browser sees it. [bins/ws-ops](../../bins/ws-ops/README.md) uses it.

`Hetzner::new(Token::new(secret)?)?.servers().await` returns the project's servers by rising id, or an `Error`, never part of a list; `volumes()` does the same for volumes. Both read `GET /v1/{servers,volumes}?sort=id:asc&page=N&per_page=50` on `https://api.hetzner.cloud`, on a new connection per page, until `meta.pagination.next_page` is null. A next page that is not the page after, or more than `MAX_PAGES` pages, is an error, so a provider that answers "next" for ever cannot keep the call in a loop.

## A reboot

`reboot(id)` sends `POST /v1/servers/{id}/actions/reboot` without a body, with the read's care: a new connection, no redirect, the call within the same 30 seconds, and a bound on the answer, `MAX_ACTION_LEN`. It returns the provider's `Action`, its id and its status when the provider answered (`running`, `success`, `error`, or `Unrecognised`), or an `Error`. The action runs on after the answer; the crate does not wait for it or read it again. What the code assumes of the API, from its reference, that no test against the provider shows:

- The reboot is graceful: the provider sends an ACPI request, and the server's operating system must act on it, or the server does not reboot. The crate does not call `reset` or `poweroff`, which cut the power.
- Success is `201` with `{"action": {"id", "command": "reboot_server", "status", "resources": [{"id", "type": "server"}], ...}}`. Only an answer that names the command `reboot_server` and the server asked for counts; any other is `Malformed`.
- Refusals come as `{"error": {"code", ...}}` with these statuses. The crate maps them to the kinds a caller can act on: 404 to `NotFound`; 409, 412 and 423 (`conflict`, `resource_unavailable`, and `locked`, an action already runs, or `protected`) to `Busy`; 403 to `Forbidden`, which for an action means the token may only read (the reference names no code of its own for that), unless its code is `maintenance`, which is `Unavailable`; 401, 429 and 5xx as for a read; 422 and every other status to `UnexpectedStatus`.

A failure after the request left, such as `TimedOut`, `Unavailable` or `Malformed`, does not show that the provider refused: the reboot may have been accepted. Reads keep their mapping, where a 404 is `UnexpectedStatus`.

## Reading a reboot again

`read_reboot(id)` sends `GET /v1/actions/{id}` with the reboot's care: a new connection, no redirect, 30 seconds, `MAX_ACTION_LEN`. It returns a `Reboot`: the server, the status (`running`, `success`, `error`, or `Unrecognised`), and for `error` the provider's code for machines if it is 1 to `MAX_CODE_LEN` (64) bytes of `a` to `z`, `0` to `9` and `_`. The message for humans is not read. The provider answers any action of the project by its id, so only one with the command `reboot_server` and exactly one resource, of the type `server`, counts; any other is `NotFound`, as a 404 is. An answer that names another action is `Malformed`. What the code assumes of the API, from its reference, that no test against the provider shows:

- `GET /v1/actions/{id}` answers 200 with `{"action": {"id", "command", "status", "progress", "started", "finished", "resources", "error"}}`, where `error` is null or `{"code", "message"}`, set if the action failed. The crate reads `id`, `command`, `status`, `resources` and the error's `code`.
- The reference says neither how long an action stays readable nor which permission of a token the read needs: a 403 is `Forbidden`, and the other refusals map as for a read of servers.
- The crate does not call `GET /v1/servers/{id}/actions/{action_id}`, which the reference marks deprecated since 30 April 2026.

## The load of a server

`load(id, from)` sends `GET /v1/servers/{id}/metrics?type=cpu,network&start=…&end=…&step=300`, for the `LOAD_HOURS` (24) hours from `from` on, with the same care: a new connection, no redirect, 30 seconds, `MAX_METRICS_LEN`. It returns a `LoadHour` for each hour that has numbers: when it starts, how many cores were busy on average, and the bytes sent over the public interface, the mean rate times 3600. Two series are read, `cpu` and `network.0.bandwidth.out`.

**No zero stands for a gap.** `NaN`, an infinity, a missing sample and a missing series count for nothing. An hour is in the answer only if both series have samples for at least half of it, so a server without numbers gives an empty list. The caller says that in words. A sample that is negative, beyond any server or no number is `Malformed`, and so is a step below a second or above an hour.

The reading is serde with a bound on the body and on each number, then one pass over the samples per hour. It cuts no bytes by hand, so it has no fuzz target.

What the code assumes of the API, from its reference (`cloud.spec.json`, `info.version` 1.0.0, read on 2026-12-28), that **no real answer has confirmed**:

- The shape: `{"metrics": {"start", "end", "step", "time_series": {name: {"values": [[Unix time, "number as text"]]}}}}`, for at most the last 30 days, with at most 500 samples a series.
- `cpu` is in percent and 100 is one full core, so a server with two cores reaches 200. The reference says to divide by the number of cores for the whole. Read the other way, every number of cores would be too low.
- `network.0.bandwidth.out` is in bytes a second, of the public interface alone. Whether what the private network carries is in it, the reference leaves open.

What the reference does not say, and what the code does until a real server has shown it:

- What a new server, or one that is off, gives: no series, no samples, `NaN` or zeros. The first three end as "no numbers". Zeros would be taken as measured.
- Whether a sample stands for the seconds before or after its time. The code counts it for the hour that holds its time, which moves at most one sample of twelve.
- Whether the provider keeps the step asked for. The code takes the step the answer names.

## A list that changes while it is read

The API pages by page number and keeps no snapshot. A server deleted between the reads of two pages moves every later server up one place, and the one that moves onto the page already read is never seen; a server created in between can come back twice. So the client checks that the pages fit together: ids rise strictly from page to page, and every page that gives `total_entries` gives the same number, which is the length of the list. A list that fails either check is `Error::Changed`, its own error and not `Malformed`, because reading again is the right answer to it; the caller decides whether and when, and the crate does not retry behind its back. Ids out of order within one page are `Malformed`: one page is one read, so the provider did not sort as asked, and reading again does not help.

What still slips through, with more than one page: a server deleted and another created between the reads of two pages leave the total as it was, and a server can be missing from the list. The API also allows a page to give no `total_entries`; such a page checks nothing, so a server deleted before the first page that gives the total can be missing too. The API offers no way to close either. A project that fits on one page, as every project of the size `infra/` declares does, is read in one answer and is not affected.

## What a volume holds

The provider's id, the name, the status, the size in GB, the location's name and country, when it was created, the server it is attached to, if any, whether it is protected against deletion, and the labels. Nothing else is parsed. A status this version does not know is `Unrecognised`, as for servers.

The attachment is the `assignee` whose type is `server`; an assignee of another type counts as not attached. An answer without the member `assignee` is `Malformed`, as one without `next_page` is for either list: read as null, it would show every volume as detached, or end a list early.

What the code assumes of `GET /v1/volumes`, from the API reference (`cloud.spec.json`, `info.version` 1.0.0, read on 2026-12-21), that no test against the provider shows: it sorts and pages as the servers' list does, and every volume has `id`, `name`, `status`, `size` (a number, in GB), `created` (RFC 3339), `location`, `assignee` (null or `{"id", "type"}`), `protection` (`{"delete": bool}`) and `labels`.

## What a server holds

The provider's id, the name, the status, the server type's name with its cores, memory and disk, the location's name and country, when it was created, and the labels. Nothing else is parsed: no address, no password, no price. The status is a closed set with `Unrecognised` for a status this version does not know, so a new status of the provider does not fail the list. Names and label keys and values are text from strangers, bounded only by `MAX_PAGE_LEN`: the screen that shows them escapes and shortens them.

`infra/servers.tf` puts two labels on each server: `service`, the name prefix of the platform, and `role`, one of `hub`, `worker`, `reviewer` and `database`. The role names the pool, so the view groups by `role`, and `service` tells the platform's servers from others in the same project.

## The token

`Token` has no `Display`, and its `Debug` prints `Token(<redacted>)`, so neither the client's `Debug` nor an error holds it. It goes only in the `Authorization` header of a request to the base the client was built with. The client follows no redirect: a `3xx` is `Error::UnexpectedStatus`. The crate logs nothing, and rustls is built without its logging feature.

## TLS

rustls 0.23 with the aws-lc-rs provider, TLS 1.3 only, against the roots of the system the service runs on (`rustls-native-certs`, which reads `/etc/ssl/certs` and its kin on Linux). rustls's `prefer-post-quantum` feature puts the hybrid group X25519MLKEM768 of aws-lc-rs first among the groups the client offers, as `docs/PLAN.md` asks ("Servers run rustls with ML-KEM key exchange preferred"); a test checks the client's hello. Hetzner's server decides which group it picks, and we cannot see which without calling it.

Building aws-lc-sys compiles C with the system's C compiler; it needs no cmake or clang on Linux, as `docs/decisions/0001-crypto-library.md` measured. That build script is most of what the crate adds to a cold build. It does not build for the client targets without their C cross-compilers, and no client needs it.

## Dependencies

| Crate | Why | Licence |
| --- | --- | --- |
| `hyper`, `hyper-util`, `http-body-util`, `bytes` | The HTTP/1.1 client the other clients of the repository use, with a bound on the body | MIT |
| `rustls`, `tokio-rustls` | TLS 1.3 on a tokio stream | Apache-2.0 OR ISC OR MIT; MIT OR Apache-2.0 |
| `aws-lc-rs` (through rustls) | The crypto provider that offers X25519MLKEM768 | ISC AND (Apache-2.0 OR ISC), with aws-lc-sys under ISC, Apache-2.0, MIT and BSD-3-Clause |
| `rustls-native-certs` | The system's certificate roots | Apache-2.0 OR ISC OR MIT |
| `time` | Parses `created` (RFC 3339) and the rate limit's reset time; already in the tree | MIT OR Apache-2.0 |
| `rcgen` (tests only) | A self-signed certificate for the test that the client refuses it | MIT OR Apache-2.0 |

## Decisions

| Decision | Chosen | Rejected, and why |
| --- | --- | --- |
| Crypto provider | aws-lc-rs, one of the two candidates `docs/PLAN.md` names, and the default of rustls | ring: it has no ML-KEM, so no hybrid group. libcrux: no rustls provider is published. graviola: younger, and x86-64 and arm64 only |
| Roots | The system's, so the distribution's updates reach them without a new build | `webpki-roots`, the Mozilla roots built in: its licence, CDLA-Permissive-2.0, is not in `deny.toml`, and the roots age with the binary |
| Protocol versions | TLS 1.3 only: the hybrid group exists only there | TLS 1.2 as a fallback, which would take a classical key exchange without a word |
| Plain `http` in tests | Allowed only to the literal addresses 127.0.0.1 and `[::1]`, where the token never leaves the machine; any other `http` base is refused when the client is built, so no typo sends it in clear | A Cargo feature or `cfg(test)` switch: features unify across the workspace, and integration tests do not see `cfg(test)`. A test certificate authority: the client would need a way in for other roots |
| A server with a broken number | Fails the whole list with `Error::Malformed` | Dropping that server: a view that leaves out a server without saying so misleads an operator |
| The reset time of a `429` | Handed on only if it is at most an hour after the system clock's time, the one place the crate reads the clock; the budget refills within the hour | Handing on any time: a provider's far date would reach a screen. No time at all: the caller could not say when to try again |
| Error bodies | Not read, except that a `403` with the code `maintenance` is `Unavailable`, not `Forbidden` | Carrying the provider's message: it is text from strangers. An error per code of the provider: a caller can act on a few kinds, and the status tells them apart |
| A reboot's answer | Must name `reboot_server` and the server asked for, or it is `Malformed` | Taking any `201`: an answer that names another action or server is not the one asked for |
| A read of an action | Must be a `reboot_server` of one server, or it is `NotFound` | Handing on any action: the provider answers every action of the project, of any resource and command. `Malformed` for another action: the provider kept its API, it is the action that is not one the crate reads |
| A failed action's code | Handed on if it has the form of a code; the message never | The message: it is text from strangers. Any code: a provider's long or odd string would reach a screen |
| What the load answers | The hours, each with both numbers or not at all | A day's mean: the busiest hour would be lost. Each series with gaps of its own: a caller would need a sentence for each mix, and both come from one place at the provider |
| The day of a load | The caller names its start | The crate reads the clock: a test would need one too |
| Connections | One per page; a project of the size `infra/` declares fits on one page | Keeping the connection for the next page: less code to get wrong for a gain only large projects see |
| A volume's server | From `assignee` | From `server`: it carries the same id, but the reference deprecates it for `assignee` |
| A volume assigned to something other than a server | Not attached | `Malformed`: a type the provider adds later would break every read |
| A volume's device path and file system | Not read | Handing them on: they are for the server's operating system, and an operator cannot act on them from the admin app |

## Not here

Each is a later change: networks, firewalls, load balancers and prices; the metrics of the disks, which count operations and not how full a disk is; any action on a volume (resize, attach, detach, protect, delete); snapshots and backups; every call that changes something at the provider but the graceful reboot. `ws-ops` keeps the last answer for a minute; the crate keeps nothing. The token is not wiped from memory when the client is dropped: `hyper`'s header value cannot be wiped.
