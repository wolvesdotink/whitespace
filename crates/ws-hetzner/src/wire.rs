//! The provider's bodies: the fields the crate reads, and the checks that
//! turn them into its own types or an [`Error`].

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::header::HeaderMap;
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::{
    Action, ActionStatus, Error, Location, MAX_CODE_LEN, Reboot, Server, ServerType, Status,
    Volume, VolumeStatus,
};

/// Bounds far above any cloud server type Hetzner sells, which has tens of
/// cores and hundreds of GB. A value past one is a broken answer.
const MAX_CORES: u16 = 1024;
const MAX_MEMORY_GB: f64 = 65_536.0;
const MAX_DISK_GB: u32 = 1_000_000;

/// Far above the largest volume the provider sells (10 TB = 10240 GB).
const MAX_VOLUME_SIZE_GB: u32 = 1_000_000;

/// Pagination, shared by every paged list of the API.
///
/// Where the reference requires a member and lets it be null, as here and in
/// [`WireVolume`], `deserialize_with` refuses an answer without it: serde
/// alone would read a missing member as null.
#[derive(Deserialize)]
struct Meta {
    pagination: Pagination,
}

#[derive(Deserialize)]
struct Pagination {
    page: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    next_page: Option<u32>,
    total_entries: Option<u64>,
}

/// A page of items, read and checked on its own.
pub(crate) struct Paged<T> {
    pub(crate) items: Vec<T>,
    /// The number of the next page, if any.
    pub(crate) next: Option<u32>,
    /// `total_entries`, if the provider gave it.
    pub(crate) total: Option<u64>,
}

/// The fields of a servers page; serde ignores the others.
#[derive(Deserialize)]
struct ServersPage {
    servers: Vec<WireServer>,
    meta: Meta,
}

#[derive(Deserialize)]
struct WireServer {
    id: NonZeroU64,
    name: String,
    status: String,
    created: String,
    server_type: WireType,
    location: WireLocation,
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct WireType {
    name: String,
    // The API documents these as numbers, not integers.
    cores: serde_json::Number,
    memory: f64,
    disk: serde_json::Number,
}

#[derive(Deserialize)]
struct WireLocation {
    name: String,
    country: String,
}

/// Checks pagination fields and within-page id ordering, shared by every
/// paged list. The next page must be the one after, so a provider cannot
/// send the client back or keep it on one page.
fn checked_page<T>(
    meta: Meta,
    items: Option<Vec<T>>,
    page: u32,
    id_of: impl Fn(&T) -> NonZeroU64,
) -> Result<Paged<T>, Error> {
    let items = items.ok_or(Error::Malformed)?;
    let after = page.checked_add(1);
    if meta.pagination.page != page || meta.pagination.next_page.is_some_and(|n| Some(n) != after) {
        return Err(Error::Malformed);
    }
    if items
        .iter()
        .zip(items.iter().skip(1))
        .any(|(a, b)| id_of(b) <= id_of(a))
    {
        return Err(Error::Malformed);
    }
    Ok(Paged {
        items,
        next: meta.pagination.next_page,
        total: meta.pagination.total_entries,
    })
}

pub(crate) fn parse_servers_page(body: &[u8], page: u32) -> Result<Paged<Server>, Error> {
    let parsed: ServersPage = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let items = parsed.servers.into_iter().map(server).collect();
    checked_page(parsed.meta, items, page, |s| s.id)
}

/// A server of ours from the wire, if its numbers and time are in range.
fn server(wire: WireServer) -> Option<Server> {
    let cores = wire.server_type.cores.as_u64()?;
    let cores = u16::try_from(cores)
        .ok()
        .filter(|c| (1..=MAX_CORES).contains(c))?;
    let disk_gb = u32::try_from(wire.server_type.disk.as_u64()?)
        .ok()
        .filter(|d| (1..=MAX_DISK_GB).contains(d))?;
    let memory_gb = wire.server_type.memory;
    if !(f64::MIN_POSITIVE..=MAX_MEMORY_GB).contains(&memory_gb) {
        return None;
    }
    Some(Server {
        id: wire.id,
        name: wire.name,
        status: status(&wire.status),
        server_type: ServerType {
            name: wire.server_type.name,
            cores,
            memory_gb,
            disk_gb,
        },
        location: Location {
            name: wire.location.name,
            country: wire.location.country,
        },
        created: OffsetDateTime::parse(&wire.created, &Rfc3339).ok()?,
        labels: wire.labels,
    })
}

/// The fields of a volumes page; serde ignores the others.
#[derive(Deserialize)]
struct VolumesPage {
    volumes: Vec<WireVolume>,
    meta: Meta,
}

#[derive(Deserialize)]
struct WireVolume {
    id: NonZeroU64,
    name: String,
    status: String,
    size: serde_json::Number,
    created: String,
    location: WireLocation,
    #[serde(deserialize_with = "Option::deserialize")]
    assignee: Option<WireResource>,
    protection: WireProtection,
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct WireProtection {
    delete: bool,
}

pub(crate) fn parse_volumes_page(body: &[u8], page: u32) -> Result<Paged<Volume>, Error> {
    let parsed: VolumesPage = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let items = parsed.volumes.into_iter().map(volume).collect();
    checked_page(parsed.meta, items, page, |v| v.id)
}

/// A volume from the wire, if its numbers and time are in range.
fn volume(wire: WireVolume) -> Option<Volume> {
    let size_gb = u32::try_from(wire.size.as_u64()?)
        .ok()
        .filter(|s| (1..=MAX_VOLUME_SIZE_GB).contains(s))?;
    let server = match wire.assignee {
        Some(ref a) if a.kind == "server" => Some(NonZeroU64::new(a.id)?),
        _ => None,
    };
    Some(Volume {
        id: wire.id,
        name: wire.name,
        status: volume_status(&wire.status),
        size_gb,
        location: Location {
            name: wire.location.name,
            country: wire.location.country,
        },
        created: OffsetDateTime::parse(&wire.created, &Rfc3339).ok()?,
        server,
        protection_delete: wire.protection.delete,
        labels: wire.labels,
    })
}

fn volume_status(wire: &str) -> VolumeStatus {
    match wire {
        "available" => VolumeStatus::Available,
        "creating" => VolumeStatus::Creating,
        _ => VolumeStatus::Unrecognised,
    }
}

fn status(wire: &str) -> Status {
    match wire {
        "running" => Status::Running,
        "initializing" => Status::Initializing,
        "starting" => Status::Starting,
        "stopping" => Status::Stopping,
        "off" => Status::Off,
        "deleting" => Status::Deleting,
        "migrating" => Status::Migrating,
        "rebuilding" => Status::Rebuilding,
        "unknown" => Status::Unknown,
        _ => Status::Unrecognised,
    }
}

/// The error of a status that every call maps alike.
pub(crate) fn refusal(status: u16, headers: &HeaderMap, body: &[u8]) -> Error {
    match status {
        401 => Error::TokenRefused,
        403 if in_maintenance(body) => Error::Unavailable,
        403 => Error::Forbidden,
        429 => Error::RateLimited {
            reset: rate_limit_reset(headers),
        },
        500 | 502 | 503 | 504 => Error::Unavailable,
        other => Error::UnexpectedStatus(other),
    }
}

/// The fields of an action's answer the client reads.
#[derive(Deserialize)]
struct WireAnswer {
    action: WireAction,
}

#[derive(Deserialize)]
struct WireAction {
    id: NonZeroU64,
    command: String,
    status: String,
    resources: Vec<WireResource>,
    error: Option<WireActionError>,
}

#[derive(Deserialize)]
struct WireActionError {
    code: String,
}

#[derive(Deserialize)]
struct WireResource {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
}

/// The action of a `201`, if it is a reboot of `server`.
pub(crate) fn parse_action(body: &[u8], server: NonZeroU64) -> Result<Action, Error> {
    let answer: WireAnswer = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let action = answer.action;
    let names_server = action
        .resources
        .iter()
        .any(|r| r.kind == "server" && r.id == server.get());
    if action.command != "reboot_server" || !names_server {
        return Err(Error::Malformed);
    }
    Ok(Action {
        id: action.id,
        status: action_status(&action.status),
    })
}

/// The reboot of a `200` to a read of `id`. Not a reboot of one server is
/// [`Error::NotFound`].
pub(crate) fn parse_reboot(body: &[u8], id: NonZeroU64) -> Result<Reboot, Error> {
    let answer: WireAnswer = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let action = answer.action;
    if action.id != id {
        return Err(Error::Malformed);
    }
    let server = match action.resources.as_slice() {
        [only] if only.kind == "server" && action.command == "reboot_server" => {
            NonZeroU64::new(only.id).ok_or(Error::Malformed)?
        }
        _ => return Err(Error::NotFound),
    };
    let status = action_status(&action.status);
    let error_code = action.error.map(|e| e.code).filter(|code| {
        status == ActionStatus::Error
            && (1..=MAX_CODE_LEN).contains(&code.len())
            && code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    });
    Ok(Reboot {
        server,
        status,
        error_code,
    })
}

fn action_status(wire: &str) -> ActionStatus {
    match wire {
        "running" => ActionStatus::Running,
        "success" => ActionStatus::Success,
        "error" => ActionStatus::Error,
        _ => ActionStatus::Unrecognised,
    }
}

/// Whether an error body is `{"error": {"code": "maintenance", ...}}`.
fn in_maintenance(body: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Body {
        error: Code,
    }
    #[derive(Deserialize)]
    struct Code {
        code: String,
    }
    serde_json::from_slice::<Body>(body).is_ok_and(|b| b.error.code == "maintenance")
}

/// The furthest ahead, in seconds, a reset time the client hands on may
/// lie. The API's budget is a number of requests per hour that refills
/// evenly, so it is full again within an hour; a later time is not one a
/// screen should show.
const MAX_RESET_AHEAD: i64 = 3600;

/// The time `RateLimit-Reset` names, a UNIX time in seconds, if it is at
/// most [`MAX_RESET_AHEAD`] after the system clock's time.
fn rate_limit_reset(headers: &HeaderMap) -> Option<OffsetDateTime> {
    let seconds: i64 = headers
        .get("ratelimit-reset")?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    if seconds > i64::try_from(now).ok()?.checked_add(MAX_RESET_AHEAD)? {
        return None;
    }
    OffsetDateTime::from_unix_timestamp(seconds).ok()
}
