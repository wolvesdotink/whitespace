# Infrastructure

This folder declares the servers of the hosted platform with [OpenTofu](https://opentofu.org) and the Hetzner Cloud provider ([`hetznercloud/hcloud`](https://search.opentofu.org/provider/hetznercloud/hcloud/latest)). It is step 1 of "Infrastructure in the admin app" in [docs/PLAN.md](../docs/PLAN.md). Nothing here has been applied: no server exists yet. [docs/deploy.md](../docs/deploy.md) goes from here to a running hub. The declaration is a proposal. The owner changes it by editing the variables in `variables.tf`, or by passing other values when they run OpenTofu.

## What is declared

| File | What |
| --- | --- |
| `versions.tf` | OpenTofu 1.13.12 or a later 1.13 release, the provider at exactly 1.72.0. `.terraform.lock.hcl` holds the provider's hashes for Linux on x86-64 and arm64 and for macOS on arm64. No backend |
| `variables.tf` | One object per role with its server type, image, location and, for a pool, its size and limits. The volume for hosted storage, the Storage Box for the backups, SSH keys and the addresses that may use SSH |
| `network.tf` | A private network `10.0.0.0/16` with one subnet `10.0.1.0/24` in the network zone `eu-central` |
| `firewalls.tf` | A firewall for each role, applied to the servers by their labels |
| `servers.tf` | The pools of hub, worker, reviewer and transcoder servers, the database server, the volumes of the database and of hosted storage, the Storage Box and the SSH keys |
| `outputs.tf` | Ids, private addresses and the pools' limits, for a later tool. No secret |
| `tests/limits.tftest.hcl` | Plans against a mock of the provider: the defaults plan, and a pool outside its limits or a location outside Germany and Finland is refused |

The shape:

- **Hub pool**: servers that run `ws-api`. Default 1, within 1 to 3.
- **Worker pool**: servers that run `ws-worker`. Default 0, within 0 to 2: at the start the hub server runs the worker too. The outbox hands each event to one dispatcher at a time (`FOR UPDATE SKIP LOCKED` in `crates/ws-core/src/dispatch.rs`), so a second worker shares the work.
- **Reviewer pool**: CPU servers for the comment reviewer's model server. Default 0, within 0 to 1. The plan picks the model by benchmark, and that benchmark also says whether a CPU is enough. Until then no reviewer server runs, and comments wait (`WS_REVIEWER_URL` unset, see the root README).
- **Transcoder pool**: servers that make smaller versions of videos ([decision 0008](../docs/decisions/0008-transcoding-service.md)). Default 0, within 0 to 5: none is rented before the owner says so. Until then every video plays as it was uploaded.
- **Database**: one server for Postgres and one volume of 50 GB for its data, attached by a separate attachment so the volume outlives the server.
- **Hosted storage**: one volume of 50 GB for the photos, attached the same way to `hub-1`, the one hub that runs hosted storage and the last server a shrinking hub pool keeps.
- **Backups**: one Storage Box, which takes them encrypted over SFTP and keeps seven daily snapshots of itself.

Every pool has a size and the limits `min` and `max`, and a validation refuses a size outside them. The later step of the plan lets an operator grow or shrink a pool from the admin app only within these limits. Pool servers hold no data on their own disks, so shrinking one is safe. The database server, both volumes and the Storage Box hold data: all carry `prevent_destroy`, so OpenTofu refuses any plan that destroys or replaces them. That guard lasts only as long as the block stands: a change that removes the `hcloud_server.database` block removes its `prevent_destroy` with it, which is why such a change stays a reviewed one. They also carry Hetzner's delete protection (the `protection` object of a server and of a volume in the [API reference](https://docs.hetzner.cloud/reference/cloud)), as a second guard against a deletion by other means, such as the console. Do not count on it against OpenTofu: the provider's documentation ("Delete Protection" in its [index](https://github.com/hetznercloud/terraform-provider-hcloud/blob/v1.72.0/docs/index.md)) says the provider lifts the lock when OpenTofu itself destroys the resource. A reading of the provider's delete code at 1.72.0 found no call that lifts it, so the documentation and the code differ; `prevent_destroy` is the guard to rely on. The provider takes SSH keys and the image at creation alone, and another value would replace a server, so every server ignores both once it runs. A later key reaches new servers by itself and a running one by hand ([docs/deploy.md](../docs/deploy.md), "Another person's SSH key"). A newer system reaches a running server by hand too, with `do-release-upgrade` on it, or with a rebuild from the new image in the console and a new set-up ("Restore" there). A change of the database's `server_type` resizes the server in place: it powers off for the resize, and with the provider's default (`keep_disk = false`) its disk grows, so it cannot go back to a smaller type. A smaller `volume_size_gb` is refused by the API; it does not destroy the volume.

The locations are limited to `fsn1` (Falkenstein), `nbg1` (Nuremberg) and `hel1` (Helsinki) by a validation on each role. Hetzner's [locations page](https://docs.hetzner.com/cloud/general/locations) lists these three as its locations in Germany and Finland, all in the network zone `eu-central`, which one private network needs. The plan's hosting rule names Germany and Finland because Hetzner states that its data centres there run on electricity from renewable sources. The owner confirms that statement before launch; this folder does not assert it.

### Firewalls

The public reaches only TCP port 443 of the hub servers. The worker, reviewer, transcoder and database servers let nothing in from the public side. SSH, port 22, is closed on every server unless `ssh_allowed_ips` names the addresses that may use it.

Hetzner's firewalls filter only the public interface. Its [firewall FAQ](https://docs.hetzner.com/cloud/firewalls/faq) answers "Can Firewalls secure traffic to my private Hetzner Cloud Networks?" with "Not yet". So the database takes connections only from the private network because nothing reaches it from the public side, and every server on the private network can reach every port of every other. Postgres must listen on its private address only, and the hosts' own firewalls narrow private traffic further. Both are the hosts' setup, `deploy/setup.sh`.

With no rule for outgoing traffic, a Hetzner firewall lets all outgoing traffic out (same page). The servers need that for updates, and the worker for the push services and the reviewer.

## Decisions for the owner

Each default is a proposal. The alternative we rejected follows each one.

- **Server types.** Hub, with the worker on it, on `cpx22`, the database on `cpx32`, of the shared AMD line that Hetzner's [API changelog](https://docs.hetzner.cloud/changelog) announced in October 2025. That line is offered in all three allowed locations (locations page). x86, so the Linux x86-64 builds that CI makes today run unchanged. Shared vCPUs, because nothing has been measured under load yet. The database one size up, because Postgres uses memory as its cache. Rejected: dedicated vCPUs (`ccx`) from the start, which cost more before any load shows they are needed; and Arm (`cax`), which needs arm64 builds of the hub. The reviewer's default `ccx33` (dedicated vCPUs) is a placeholder that costs nothing at size 0; the benchmark picks its type.
- **Image.** `ubuntu-26.04`, which the API changelog lists as available. Rejected: Debian, which would serve as well; choose one and keep it across roles.
- **The hub server runs the worker at the start.** Rejected: a worker server from the first day, which costs a machine before any load asks for it. Set `worker.size` to 1 to have one.
- **A volume for hosted storage, on the first hub.** `ws-storage` keeps files on a disk, so one hub holds them. Rejected for now: an S3 backend in `ws-storage` with a bucket on Object Storage, which is a change of the provider and a third-party OpenTofu provider before the first photo.
- **The backups on a Storage Box in Helsinki**, away from the servers in Falkenstein and in a data centre the hosting rule allows. Rejected: Hetzner's server backups, which leave out volumes; Object Storage, whose buckets and keys the provider does not declare. The API requires a password for the box, which lands in the state.
- **One database server, no standby.** One server and one volume are the smallest that runs the platform. A standby needs replication and a way to fail over, which is more to run than the start needs. Rejected: a second server with streaming replication. The volume and the backups are what protect the data.
- **One location.** Every role but the transcoder defaults to `fsn1`, so these servers sit together and a volume can attach to the database server, which needs both in the same location ("Create a Volume" in the [API reference](https://docs.hetzner.cloud/reference/cloud#tag/volumes)). Rejected: spreading roles over locations, which would add latency between hub and database for no gain while there is one database.
- **The transcoder in Helsinki**, on `cpx22`, where that type costs less and a job of minutes does not notice the way to Falkenstein. The private network spans both. Rejected: the location of the hub; and a server that starts only when a video waits, which needs the token that can delete every server.
- **No load balancer.** With one hub, DNS points at that server. Rejected for now: an `hcloud_load_balancer`, which the provider reaches and which a hub pool of more than one needs (or DNS records for each hub). Before the hub pool grows past one, read "Before the hub pool grows" below.
- **SSH closed by default.** No address may use SSH until the owner names one in `ssh_allowed_ips`. Rejected: SSH open to everyone with key login only, which leaves the port open to every scanner. Without keys in `ssh_public_keys`, the API makes a root password for each server and returns it once (the `root_password` field of "Create a Server" in the [API reference](https://docs.hetzner.cloud/reference/cloud#tag/servers)); the provider has no attribute that keeps it, so it does not land in the state and nobody can read it later. So put the keys of everybody who runs the servers in `ssh_public_keys` before the first `apply`. Without one, a server takes password logins over SSH from whatever `ssh_allowed_ips` names, and the way back in is a password reset, in the Hetzner Console or through the API, or the rescue system.
- **Public addresses on every server.** Each server gets a public IPv4 and IPv6 address, the provider's default. The firewalls close them, and the servers reach the internet through them. Rejected: servers on the private network only, which then need a NAT gateway of their own to reach the internet.
- **Where the state lives: open.** OpenTofu's state holds the ids and addresses of every server, and must not sit in this repository (`.gitignore` excludes `*.tfstate`). No backend is declared. The options: an S3 backend on Hetzner Object Storage in an allowed location, which keeps the state with the provider the rule allows (OpenTofu's S3 backend locks through conditional writes, `use_lockfile`, which we have not checked Hetzner Object Storage supports); the encrypted state of OpenTofu (its `encryption` block) on top of any backend; or a state service of others, which the hosting rule would have to cover. The owner picks one before the first `apply`, together with the pipeline that applies.

## What the provider does not reach

- **Object Storage.** Hetzner offers S3-compatible Object Storage in `fsn1`, `nbg1` and `hel1` (locations page), but the provider's guide [Use Hetzner Object Storage (S3)](https://github.com/hetznercloud/terraform-provider-hcloud/blob/v1.72.0/docs/guides/s3-object-storage.md) says: "there's no native Hetzner Cloud API to manage the S3 buckets and credentials", and points to third-party providers ([Hetzner's example with the MinIO provider](https://docs.hetzner.com/storage/object-storage/getting-started/creating-a-bucket-minio-terraform/)). A bucket would be declared that way, with S3 credentials made in the Hetzner Console. We declare none.
- **GPU servers.** The Cloud API has no GPU server type: `gpu` appears nowhere in its [OpenAPI document](https://docs.hetzner.cloud/cloud.spec.json). Hetzner sells GPU servers as dedicated servers ([GPU line](https://www.hetzner.com/dedicated-rootserver/matrix-gpu/)), ordered and managed outside the Cloud API, so the provider does not reach them. If the benchmark says the reviewer needs a GPU, that server is ordered by hand and written down here, and it joins the private network through a vSwitch (subnet type `vswitch` in the API reference's section on networks).
- **Hetzner's own inference service.** The provider reaches tokens of the Hetzner Inference API (`hcloud_inference_token`, marked experimental). It serves models of Hetzner's choosing over HTTPS, and `WS_REVIEWER_URL` takes plain `http` only today. It is not declared; whether the reviewer could use it is a question for the benchmark and for the privacy of comment text.

## Does the API give the bill?

No. It gives list prices, not invoices or usage.

- **Prices: yes.** The Cloud API's `GET /pricing` ([API reference, Pricing](https://docs.hetzner.cloud/reference/cloud#tag/pricing)) returns, in the project owner's currency and with their VAT rate, the hourly and monthly price of each server type per location with its included traffic and the price per TB beyond it, and the prices of volumes, primary IPs, floating IPs, images, server backups and load balancer types.
- **Usage: in part.** `GET /servers/{id}/metrics` returns a server's CPU, disk and network metrics, network traffic included. It says what a server did, not what it costs.
- **Invoices and the amount used: no.** Neither the Cloud API's [OpenAPI document](https://docs.hetzner.cloud/cloud.spec.json) nor the one of the Hetzner API at `api.hetzner.com` ([hetzner.spec.json](https://docs.hetzner.cloud/hetzner.spec.json), Storage Boxes and inference) has an endpoint for invoices or for what a project has spent. The word "invoice" appears in neither (read on 2026-12-20). Object Storage has no price in `GET /pricing` either.

So `ws-ops` can show list prices and what runs, and estimate a month from them. The bill itself has to come from the invoices in the Hetzner Console, entered by finance, until Hetzner offers it through an API. Hetzner's prices: [hetzner.com/cloud](https://www.hetzner.com/cloud). This folder states no cost: prices change.

## Check it without an account

You need OpenTofu 1.13.12, the version CI pins. None of these commands needs a token or reaches an account; `init` downloads the provider from the OpenTofu registry and checks it against the lock file.

```sh
tofu fmt -check -recursive infra
tofu -chdir=infra init -backend=false -lockfile=readonly
tofu -chdir=infra validate
tofu -chdir=infra test
```

`validate` does not evaluate the values of variables, so it cannot show that a validation refuses a value. `test` does: it plans against a mock of the provider, without a token. The CI job `checks` runs all four.

Before the first `tofu apply`, check in the console or with the API (`server_types`: `locations`, `available`) that `hel1` and the other locations offer the server types named in `variables.tf`. Hetzner's documents do not say it for each location.

To plan or apply, the provider reads the API token of a Hetzner Cloud project from `HCLOUD_TOKEN`. No variable holds it and no file names it. Once the pipeline exists, nobody applies from a laptop: the plan makes every change to what is declared a reviewed change that a pipeline applies.

To update the provider, change its version in `versions.tf`, then run `tofu -chdir=infra init -upgrade -backend=false` and `tofu -chdir=infra providers lock -platform=linux_amd64 -platform=linux_arm64 -platform=darwin_arm64`, and commit the lock file.

### Before the hub pool grows

More than one hub needs a load balancer or a DNS record for each hub; hosted storage on one hub only, `hub-1`, whose files no other hub can serve; and the rate limits of the root README count per process, so each hub keeps its own budgets.

### A provider update that is due

Hetzner's [API changelog](https://docs.hetzner.cloud/changelog) of 27 October 2026 deprecates attaching a volume through its `server` property, with removal on 27 October 2027. Provider 1.72.0 attaches that way, so the provider needs an update before then.

## What is not here

Each is a later change: monitoring beyond the alerts of [docs/deploy.md](../docs/deploy.md); a server for the service `ws-ops` that holds the provider's token; a pipeline that plans or applies; a staging environment. DNS and TLS certificates are steps of that guide.
