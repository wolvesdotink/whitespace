//! What the crate answers: servers, volumes, actions and reboots, with
//! their numbers and times already checked.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use time::OffsetDateTime;

/// What runs at the provider, as the operators' first view needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    /// The provider's id of the server.
    pub id: NonZeroU64,
    /// Its name, unique in the project.
    pub name: String,
    /// What it is doing.
    pub status: Status,
    /// Its type, which says what it has.
    pub server_type: ServerType,
    /// Where it runs.
    pub location: Location,
    /// When it was created.
    pub created: OffsetDateTime,
    /// Its labels. `infra/servers.tf` sets `service` and `role`. Keys and
    /// values are text from strangers, bounded only by [`MAX_PAGE_LEN`](crate::MAX_PAGE_LEN):
    /// the screen that shows them escapes and shortens them.
    pub labels: BTreeMap<String, String>,
}

/// An action the provider accepted. It runs on after the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    /// The provider's id of the action.
    pub id: NonZeroU64,
    /// How far it got when the provider answered.
    pub status: ActionStatus,
}

/// A reboot of one server, read again by its action's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reboot {
    /// The server it reboots.
    pub server: NonZeroU64,
    /// How far it got.
    pub status: ActionStatus,
    /// For an action that ended in [`ActionStatus::Error`], the provider's
    /// fixed code for machines, such as `action_failed`, if it is 1 to
    /// [`MAX_CODE_LEN`](crate::MAX_CODE_LEN) bytes of `a` to `z`, `0` to `9` and `_`. The
    /// provider's message for humans is not read.
    pub error_code: Option<String>,
}

/// What one server did in one hour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoadHour {
    /// When the hour starts.
    pub start: OffsetDateTime,
    /// How many cores were busy on average: 1.5 is one and a half.
    pub cores: f64,
    /// The bytes sent over the public interface, from the mean rate.
    pub sent_bytes: f64,
}

/// The status of an action, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionStatus {
    /// `running`.
    Running,
    /// `success`.
    Success,
    /// `error`.
    Error,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}

/// The status of a server, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// `running`.
    Running,
    /// `initializing`.
    Initializing,
    /// `starting`.
    Starting,
    /// `stopping`.
    Stopping,
    /// `off`.
    Off,
    /// `deleting`.
    Deleting,
    /// `migrating`.
    Migrating,
    /// `rebuilding`.
    Rebuilding,
    /// `unknown`: the provider does not know.
    Unknown,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}

/// A server type and what a server of it has.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerType {
    /// Its name, such as `cpx22`.
    pub name: String,
    /// CPU cores.
    pub cores: u16,
    /// Memory in GB, as the API gives it: a number that need not be whole.
    pub memory_gb: f64,
    /// Disk in GB.
    pub disk_gb: u32,
}

/// A location of the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Its name, such as `fsn1`.
    pub name: String,
    /// Its country, as an ISO 3166-1 alpha-2 code.
    pub country: String,
}

/// A volume of the project, as an operator needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    /// The provider's id of the volume.
    pub id: NonZeroU64,
    /// Its name, unique in the project.
    pub name: String,
    /// What it is doing.
    pub status: VolumeStatus,
    /// Size in GB.
    pub size_gb: u32,
    /// Where it is.
    pub location: Location,
    /// When it was created.
    pub created: OffsetDateTime,
    /// The server it is attached to, if it is attached to one. Read from
    /// `assignee` where the type is `server`. An assignee of another type
    /// is treated as not attached: the volume is attached to a resource
    /// the code does not model. The deprecated `server` field is not read.
    pub server: Option<NonZeroU64>,
    /// Whether the provider refuses to delete it.
    pub protection_delete: bool,
    /// Its labels. `infra/servers.tf` sets `service` and `role` on the
    /// volume it declares.
    pub labels: BTreeMap<String, String>,
}

/// The status of a volume, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeStatus {
    /// `available`.
    Available,
    /// `creating`.
    Creating,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}
