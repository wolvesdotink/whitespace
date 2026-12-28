//! What the provider remembers: the `StateStore` seam.
//!
//! Each method that changes state is one atomic step of sections 10.3,
//! 10.4 and 16 of `docs/protocol/storage.md`. An implementation MUST, in
//! each step that reads the provider clock:
//!
//! 1. take the lock the step names (the grant id lock for a grant record,
//!    the content id lock for a retain until and an attached generation,
//!    several content id locks in ascending order of content id, never a
//!    grant id lock and a content id lock together);
//! 2. only then read the provider clock, which is the larger of the system
//!    time, read from the [`SystemClock`] passed in at this moment, and the
//!    largest value stored, and store the reading durably in the same step
//!    if the step acts on it. A step that acts on the reading first takes
//!    the lock of the stored value, and reads the system time only once it
//!    holds that lock, never before a wait;
//! 3. make the whole step durable before it returns.
//!
//! A step acts on a reading when it changes stored state because of the
//! reading, or refuses a request because of it. Serving an object that is
//! live by the reading is not acting on it: every earlier reading serves
//! the object too, so a clock that goes back later undoes nothing. A step
//! may always store a reading it does not act on. A step that serves
//! without storing samples the system time before it reads the stored
//! value, so that its reading is never below the provider clock at the
//! moment it sampled.
//!
//! The grant id lock MUST exist whether or not a record exists for the
//! grant id, so that a reservation and a release or a staging step of
//! the same grant id are ordered before the reservation committed.
//!
//! [`PgStateStore`] is the implementation for Postgres.

mod postgres;

use std::future::Future;

use ws_protocol::{AccountId, ContentId, GrantId, MediaType, ObjectState, UnixTime};

pub use postgres::{
    AccountEnded, AttachedObjects, BackendBinding, ClaimMode, EndedGrant, Inventory, MIGRATIONS,
    PgStateStore, RenewedFuture, RenewedObjects, SCHEMA, StateClaim, WithheldFuture,
    WithheldObject, delist_content, end_account, has_state, held_by, hold_end, limit_hold,
    object_file,
};

use crate::{AccountLimits, AccountUsage, GenerationId, StorageError, SystemClock, UploadId};

/// A held backend fence of a generation, see
/// [`StorageBackend`](crate::StorageBackend). Dropping it releases the
/// fence.
pub type HeldFence = Box<dyn std::any::Any + Send>;

/// Waits for the backend fence of a generation and takes it. A release of
/// a reservation calls it before it commits the listing of the staged
/// generation. It may not wait for a lock of the state store.
pub type Fencer = dyn Fn(
        GenerationId,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<HeldFence, StorageError>> + Send>>
    + Send
    + Sync;

/// Takes the backend fence of a generation if it is free, without
/// waiting, and returns `None` if it is held. Record removal calls it
/// before it commits the listing of the staged generation.
pub type TryFencer = dyn Fn(GenerationId) -> Result<Option<HeldFence>, StorageError> + Send + Sync;

/// A new reservation of a grant id, section 10.3 step 4.
///
/// The provider picks the upload id and the generation id of the staged
/// bytes before it reserves, so the record names the generation and
/// restart recovery can discard it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    /// The grant id to reserve.
    pub grant_id: GrantId,
    /// The upload that holds the reservation.
    pub upload_id: UploadId,
    /// Where this upload stages its bytes.
    pub generation: GenerationId,
    /// The grant's expires at.
    pub grant_expires_at: UnixTime,
    /// The account the grant names, for accounting and its limits.
    pub account: AccountId,
    /// The grant's content id. An upload of an object that a live hold of
    /// the account already charges adds no bytes to the account's usage.
    pub content_id: ContentId,
    /// The grant's size.
    pub size: u64,
    /// The limits of the account, checked in the same step.
    pub limits: AccountLimits,
}

/// The result of [`StateStore::reserve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveOutcome {
    /// A reserved record now exists for this upload.
    Reserved,
    /// The provider clock, read under the grant id lock, is at or after
    /// the completion deadline. Nothing was created.
    Expired,
    /// The key that signed the grant may no longer sign grants at the
    /// provider clock read under the grant id lock, section 12. Nothing was
    /// created.
    KeyRetired,
    /// A record for the grant id exists, reserved or completed. Nothing
    /// was changed and no clock was read.
    InUse,
    /// The upload would pass a limit of its account. Nothing was changed
    /// and no clock reading was stored.
    Limited,
    /// The grant id is on the revocation list, or the grant's account is
    /// on the list of ended accounts: the hub ended the grant's account,
    /// see [`end_account`]. Nothing was changed and no clock was read.
    Revoked,
}

/// Verified staged bytes and the grant they came with. Step 1 notes this
/// in the grant record, step 2 attaches it, and restart recovery reads it
/// back from the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StagedObject {
    /// The grant id of the upload.
    pub grant_id: GrantId,
    /// The staged generation.
    pub generation: GenerationId,
    /// The grant's content id.
    pub content_id: ContentId,
    /// The grant's size.
    pub size: u64,
    /// The grant's media type.
    pub media_type: MediaType,
    /// The grant's expires at, which fixes the completion deadline.
    pub grant_expires_at: UnixTime,
    /// The account the grant names. `None` for a record stored before
    /// accounts were noted.
    pub account: Option<AccountId>,
}

/// The result of [`StateStore::complete_reservation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompleteOutcome {
    /// The record is completed and notes the staged generation.
    Completed,
    /// No reserved record holds this upload's id. No record changed.
    NoReservation,
    /// The completion deadline has passed. No record changed.
    DeadlinePassed,
}

/// The result of [`StateStore::make_servable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServableOutcome {
    /// The staged generation is now attached and the upload hold started.
    Attached {
        /// The generation this step detached first, if any: that of an
        /// object that was no longer live, deleted as the deletion
        /// decision does, or one whose file was missing or of another
        /// length than its recorded size. It is on the list of generations
        /// to delete.
        detached: Option<GenerationId>,
    },
    /// Another generation was attached already, and this step found its
    /// file present at its recorded length under the content id lock.
    /// The staged one is on the list of generations to delete, and the
    /// upload hold started.
    AlreadyAttached,
    /// The staged generation was attached by an earlier run of this step,
    /// before a crash. The upload hold started again, which changes
    /// nothing a repeat would not.
    AttachedBefore,
    /// The completion deadline has passed. Nothing is attached, no retain
    /// until changed, and the staged generation is on the list of
    /// generations to delete.
    DeadlinePassed,
    /// The content id is delisted. Nothing is attached, no retain until
    /// changed, and the staged generation is on the list of generations to
    /// delete.
    Delisted,
    /// Attaching the bytes would make a charge that exceeds an account's
    /// byte limit: the uploader's, or that of a live hold without a size
    /// that a lease recorded while the object was absent. Nothing is
    /// attached, no hold and no retain until changed, the object stays
    /// absent, and the staged generation is on the list of generations to
    /// delete.
    Limited {
        /// A generation this step detached before the admission, as in
        /// [`ServableOutcome::Attached`]. It stays detached.
        detached: Option<GenerationId>,
    },
    /// Another step decided the staged generation before, and it is not
    /// attached, or the record is gone. Nothing changed. Its bytes may be
    /// deleted already.
    Discarded,
    /// The grant id is on the revocation list, or the record's account is
    /// on the list of ended accounts: the hub ended the grant's account,
    /// see [`end_account`]. Nothing is attached, no hold and no retain
    /// until changed, and the staged generation is on the list of
    /// generations to delete.
    Revoked,
}

/// A verified lease to apply with [`StateStore::accept_lease`].
#[derive(Debug, Clone, Copy)]
pub struct LeaseRequest<'a> {
    /// The account the lease names, which pays for the bytes it keeps.
    pub account: AccountId,
    /// The content ids the lease lists, without duplicates.
    pub objects: &'a [ContentId],
    /// The lease's issued at.
    pub issued_at: UnixTime,
    /// The lease's retain until, [`UnixTime::NEVER`] for none.
    pub retain_until: UnixTime,
    /// The limits of the account. Only the byte limit applies to a lease.
    pub limits: &'a AccountLimits,
    /// Apply the lease only if every object is present, its bytes
    /// included, and otherwise change nothing. The hosted hub asks for
    /// this at registration, see [`Provider::accept_lease_if_present`](crate::Provider::accept_lease_if_present).
    pub require_present: bool,
}

/// The result of [`StateStore::accept_lease`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseOutcome {
    /// Every retain until was raised.
    Accepted {
        /// The states, in the order of the content ids passed in.
        states: Vec<ObjectState>,
        /// For each content id, in the same order, the generation that
        /// was attached when the state was decided present and its
        /// recorded size, so that the provider can check that a file of
        /// that length exists.
        attached: Vec<Option<(GenerationId, u64)>>,
        /// The generations this step detached: those of objects that were
        /// no longer live, deleted first as the deletion decision does, and
        /// those whose file was missing or of another length than the
        /// recorded size. They are on the list of generations to delete.
        ended: Vec<GenerationId>,
    },
    /// Check 3 or 4 of section 10.4 failed at the provider clock read
    /// under the locks. Nothing changed but the stored clock reading.
    Expired,
    /// The lease's account is on the list of ended accounts: the hub
    /// ended it, see [`end_account`]. Nothing changed but the stored clock
    /// reading.
    AccountEnded,
    /// The key that signed the lease may no longer sign leases at the
    /// provider clock read under the locks, section 12. Nothing changed.
    KeyRetired,
    /// The new holds of the lease's account would take it above its byte
    /// limit, counting its pending uploads and the capacity its holds
    /// reserve for absent objects (section 13 of the HTTP binding).
    /// Nothing changed and no clock reading was stored.
    Limited,
    /// The lease asked to be applied only if every object is present, and
    /// these are not. Nothing changed but the stored clock reading.
    NotAllPresent {
        /// The positions, in the lease's objects, of the objects that are
        /// absent: not attached, no longer live, delisted, or without
        /// their bytes.
        absent: Vec<usize>,
        /// The positions and the attached generations of the objects
        /// whose bytes the backend does not have, for the provider to
        /// detach.
        missing: Vec<(usize, GenerationId)>,
    },
}

/// The result of [`StateStore::detach_missing`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingOutcome {
    /// The generation was attached and its bytes are missing. It is
    /// detached and on the list of generations to delete; the retain until
    /// and the holds stay, so an upload of the same bytes attaches again.
    Detached,
    /// The generation is no longer attached to the content id. Nothing
    /// changed.
    NotAttached,
    /// The bytes exist after all. Nothing changed.
    Present,
}

/// Checks for each generation, passed in with its recorded size, whether
/// its published bytes are missing: no regular file under its final name,
/// or one of another length. The answers come in the order of the
/// generations. The caller holds their content id locks. So the check ends
/// within a fixed time, with an error if the backend does not answer, and
/// the step then changes nothing.
pub type MissingCheck = dyn Fn(
        Vec<(GenerationId, u64)>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Vec<bool>, StorageError>> + Send>>
    + Send
    + Sync;

/// A page of [`StateStore::deletion_candidates`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CandidatePage {
    /// The objects to decide.
    pub ended: Vec<ContentId>,
    /// How many ended objects of the page wait for a renewal, see
    /// [`PgStateStore::renewed_by`].
    pub waiting: usize,
    /// What the next page starts after. `None` after the last page.
    pub next: Option<(UnixTime, ContentId)>,
}

/// The result of [`StateStore::decide_deletion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The object is live, or waits for a renewal, see
    /// [`PgStateStore::renewed_by`]. Nothing changed.
    Live,
    /// The content id has no retain until. Nothing changed.
    NoObject,
    /// The retain until is removed. If a generation was attached, it is
    /// detached and on the list of generations to delete.
    Removed {
        /// The detached generation, if any.
        detached: Option<GenerationId>,
    },
}

/// The result of [`StateStore::remove_record`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalOutcome {
    /// The record is gone. For a reserved record, its staged generation
    /// is on the list of generations to delete, put there in the same
    /// step, and is returned so that the caller can delete it at once.
    Removed {
        /// The staged generation of a removed reserved record, listed for
        /// deletion.
        listed: Option<GenerationId>,
    },
    /// The provider clock is before the completion deadline. The record
    /// stays.
    Kept,
    /// No record exists.
    Gone,
    /// The record is completed and its staged generation is neither
    /// attached nor discarded. Handle it as on restart, then try again.
    Pending(StagedObject),
    /// The record is reserved and may be removed, but somebody holds the
    /// backend fence of its staged generation. Nothing changed. Wait for
    /// the fence outside any step, release it, then try again.
    Busy(GenerationId),
}

/// What the provider serves for a content id, section 11.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    /// The attached generation.
    pub generation: GenerationId,
    /// The size of the object.
    pub size: u64,
    /// The stored media type, section 10.3 "Media type". A hint only.
    pub media_type: MediaType,
    /// The first provider clock value at which the object is no longer
    /// live by its retain until, see [`rules::live_until`](crate::rules::live_until).
    /// A later lease can move it later; a delisting ends the object before.
    pub live_until: UnixTime,
}

/// The delist feed of section 7.1 of the HTTP binding, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelistFeed {
    /// The cursor to ask the hub with next: 0, or the next of the last
    /// page whose delistings are all durable.
    pub cursor: u64,
    /// The provider clock value from which the alert of section 16.3
    /// counts: when the provider last verified a fresh page, or when it
    /// first stored the feed.
    pub fresh_since: UnixTime,
}

/// The provider's durable state. See the module documentation for the
/// rules every implementation follows.
pub trait StateStore: Send + Sync + 'static {
    /// Reads the provider clock and stores the reading durably, section
    /// 10.3. Used where the provider acts on the clock outside an atomic
    /// step that changes a record: verifying a grant or a lease envelope,
    /// and picking candidates for a sweep.
    fn clock(
        &self,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<UnixTime, StorageError>> + Send;

    /// Section 10.3 step 4. Takes the grant id lock. If a record exists,
    /// refuses without reading the clock. If the reservation's account has
    /// limits, takes a lock of the account. Then reads the provider clock
    /// once, and at that one reading refuses without storing it if the new
    /// upload would pass a limit, counted as
    /// [`upload_usage`](Self::upload_usage) counts, asks `signer_eligible`
    /// whether the key that signed the grant may still sign grants
    /// (section 12), checks the completion deadline, and creates a
    /// reserved record that notes the account, the content id and the size.
    ///
    /// The account lock orders the steps that admit bytes for one account,
    /// reservations and leases, in every process, so the limits hold
    /// across processes.
    fn reserve(
        &self,
        reservation: &Reservation,
        signer_eligible: &(dyn Fn(UnixTime) -> bool + Sync),
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<ReserveOutcome, StorageError>> + Send;

    /// Section 10.3, after a failed upload. Taking the grant id lock,
    /// deletes the reserved record if it still holds `upload_id`, and in
    /// the same step lists its staged generation for deletion. Returns
    /// whether it deleted one. If it did not, the record is gone, held by
    /// another upload or completed, and this upload's generation is not
    /// its to delete: whoever removed the record listed it, and a
    /// completed record belongs to restart recovery and record removal.
    ///
    /// Before the step commits a listing, it waits for the backend fence
    /// of the generation with `fence` and holds it until the commit. So a
    /// creation of the generation that still runs, after the session of
    /// its staging step ended, ends before the listing, and none starts
    /// after it. `fence` may not wait for a lock of the state store. Its
    /// wait can last for the current holder of a fence that shares a lock
    /// with this one, and for every waiter ahead of it on that lock; the
    /// step holds the grant id lock meanwhile, but not the provider clock.
    fn release_reservation(
        &self,
        grant_id: GrantId,
        upload_id: UploadId,
        fence: &Fencer,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Section 10.3 "While receiving": creates the staged generation of
    /// an upload. Takes the grant id lock and checks that a reserved record
    /// for `grant_id` still holds `upload_id`. If none does, returns `None`
    /// and calls neither closure. Otherwise waits for the backend fence of
    /// the generation with `fence`, confirms with a read that waits for no
    /// lock that the step still holds its locks, then calls `create` with
    /// the fence, and releases the locks only once `create` returned.
    ///
    /// So a step that removes the record and lists its generation either
    /// comes first, and no generation is created, or waits until the
    /// generation exists, and its cleanup then finds the bytes. If the
    /// store loses its locks before the confirming read, for example
    /// because its database session ended, the read fails and nothing is
    /// created. If it loses them after the read, a deletion of the
    /// generation waits for the fence, so it removes what `create` made.
    /// Neither closure may wait for a lock of the state store.
    fn stage<G, T, FF, FFut, CF, CFut>(
        &self,
        grant_id: GrantId,
        upload_id: UploadId,
        fence: FF,
        create: CF,
    ) -> impl Future<Output = Result<Option<T>, StorageError>> + Send
    where
        G: Send,
        T: Send,
        FF: FnOnce() -> FFut + Send,
        FFut: Future<Output = Result<G, StorageError>> + Send,
        CF: FnOnce(G) -> CFut + Send,
        CFut: Future<Output = Result<T, StorageError>> + Send;

    /// Section 10.3 step 1. Takes the grant id lock, checks that a
    /// reserved record holds `upload_id`, then reads the provider clock and
    /// checks the completion deadline. If both pass, marks the record
    /// completed with the staged object noted in it.
    fn complete_reservation(
        &self,
        staged: &StagedObject,
        upload_id: UploadId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<CompleteOutcome, StorageError>> + Send;

    /// Section 10.3 step 2, also used by restart recovery. Takes the
    /// content id lock, then locks the grant record of `staged.grant_id`
    /// and checks that it is completed, names `staged.generation` and is
    /// still pending. If not, another step decided the generation or the
    /// record is gone, and this step changes nothing: it reports
    /// [`ServableOutcome::AttachedBefore`] if the generation is attached,
    /// [`ServableOutcome::Discarded`] otherwise.
    ///
    /// Otherwise it reads the provider clock and checks the completion
    /// deadline again and the delist list. If the deadline passed or the
    /// content id is delisted, attaches nothing and lists the staged
    /// generation for deletion. Otherwise, if another generation is
    /// attached and `missing` reports its file missing or of another
    /// length than its recorded size, it first detaches that generation as
    /// [`detach_missing`](Self::detach_missing) does, keeping the retain
    /// until and the holds. `missing` runs under the content id lock and
    /// before any other lock of the step, and reads only metadata. Then, if
    /// the object is no longer live, it deletes it as the deletion decision
    /// does. Then it attaches the staged generation with its media type if
    /// none is attached, or lists it for deletion if one is, and in both
    /// cases raises the retain
    /// until to the clock plus the upload hold, and the hold of the
    /// record's account to the same end. In every one of these
    /// cases it notes in the record, in the same step, that the generation
    /// is no longer pending.
    ///
    /// When it would attach the bytes, it admits in the same step every
    /// charge the attachment makes, at the same clock reading: the
    /// uploader's upload hold, which replaces its pending upload, and the
    /// size of every live hold without a size that a lease recorded while
    /// the object was absent. With a byte limit in `limits`, it takes the
    /// locks of the uploader and of each account with a hold without a
    /// size, after the content id lock and in ascending order. If any
    /// charge exceeds its account's limit, it attaches nothing, changes no
    /// hold, lists the staged generation for deletion, notes the record
    /// settled and returns [`ServableOutcome::Limited`]. Otherwise each
    /// live hold without a size now charges the object's size.
    fn make_servable(
        &self,
        staged: &StagedObject,
        limits: &AccountLimits,
        missing: &MissingCheck,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<ServableOutcome, StorageError>> + Send;

    /// Restart recovery, section 10.3: deletes every reserved record and,
    /// in the same step, lists their staged generations for deletion.
    /// Returns those generations. A step that holds the grant id lock of
    /// one of these records and has seen it finishes first.
    fn take_reserved_records(
        &self,
    ) -> impl Future<Output = Result<Vec<GenerationId>, StorageError>> + Send;

    /// Restart recovery, section 10.3: every completed record whose staged
    /// generation is neither attached nor discarded, that is still pending.
    /// A hint: [`make_servable`](Self::make_servable) and
    /// [`discard_generation`](Self::discard_generation) check again under
    /// the lock of the record's row.
    fn pending_records(
        &self,
    ) -> impl Future<Output = Result<Vec<StagedObject>, StorageError>> + Send;

    /// Section 10.3, restart: discards the staged generation of a pending
    /// completed record. Takes the content id lock, then locks the record
    /// as [`make_servable`](Self::make_servable) does. If the record is
    /// still pending and the generation is not attached, lists it for
    /// deletion; if it is still pending, notes in the same step that it is
    /// no longer. Changes nothing if the record is not pending. Reports
    /// [`ServableOutcome::AttachedBefore`] if the generation is attached,
    /// [`ServableOutcome::Discarded`] otherwise.
    fn discard_generation(
        &self,
        staged: &StagedObject,
    ) -> impl Future<Output = Result<ServableOutcome, StorageError>> + Send;

    /// Whether any record, attachment or deletion list names the
    /// generation. Restart recovery deletes generations that nothing
    /// names, section 10.4 "Restart".
    fn generation_referenced(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Section 10.4 "Accepting a lease", step 2. Takes the locks of all
    /// objects of `lease` in ascending order, and asks `missing`, under
    /// those locks alone, whether the file of each attached generation is
    /// missing or of another length than its recorded size; an object
    /// whose file is missing counts as absent in everything that follows.
    /// Then it takes the account lock if the account has a byte limit,
    /// then reads the provider clock, asks
    /// `signer_eligible` whether the key that signed the lease may still
    /// sign leases at that reading (section 12), and checks the lease again
    /// by checks 3 and 4.
    ///
    /// If the lease has [`LeaseRequest::require_present`], it then checks
    /// each object: attached, live, not delisted, and with its file. If any
    /// is not, it changes nothing and returns
    /// [`LeaseOutcome::NotAllPresent`].
    ///
    /// Then it admits the lease's new holds at the same reading: a hold is
    /// new where the account has no live hold on the object that charges a
    /// size, and it charges the object's size if the object is attached
    /// and live at the reading and its file is present. A live hold with a
    /// size on an object whose file is missing keeps its size; a new hold
    /// on it has none. A hold of the account that has passed at
    /// the reading is no hold, and the raise overwrites it. If the new
    /// holds would take the account above its byte limit, counting its
    /// pending uploads and the capacity its holds reserve for absent
    /// objects, it changes nothing and returns [`LeaseOutcome::Limited`].
    /// The new holds are counted in the same snapshot as the rest, and a
    /// pending upload of the account for an object that a new hold charges
    /// counts once. A store with [`PgStateStore::renewed_by`] applies the
    /// limit only to a conditional lease.
    ///
    /// Otherwise it raises each retain until to the lease's, and decides
    /// each state after the raise. In the same step it raises the hold of
    /// the lease's account on each object, so that account pays for the
    /// bytes while the lease keeps them. An object that is no longer live
    /// at the reading is first deleted as the deletion decision does, so
    /// the lease never brings it back and it is absent, except in a store
    /// that keeps it for this lease, see [`PgStateStore::renewed_by`]. A
    /// generation whose file is missing is detached in the same step, as
    /// [`detach_missing`](Self::detach_missing) does, and its object is
    /// absent. The states come back in the order of the lease's objects.
    fn accept_lease(
        &self,
        lease: &LeaseRequest<'_>,
        signer_eligible: &(dyn Fn(UnixTime) -> bool + Sync),
        missing: &MissingCheck,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<LeaseOutcome, StorageError>> + Send;

    /// The generation attached to `content_id` and its recorded size, if
    /// any, without a lock. A hint for
    /// [`detach_missing`](Self::detach_missing), which checks again under
    /// the lock.
    fn attached_generation(
        &self,
        content_id: ContentId,
    ) -> impl Future<Output = Result<Option<(GenerationId, u64)>, StorageError>> + Send;

    /// Reconciles an attached generation whose bytes the backend does not
    /// have. Takes the content id lock, and if `generation` is still
    /// attached to `content_id`, waits for the backend fence of the
    /// generation with `fence` and asks `missing` under the fence whether
    /// its bytes are missing or of another length than the recorded size.
    /// Only then it detaches the generation and
    /// lists it for deletion. The retain until and the holds stay, so the
    /// capacity of the holds stays reserved and a verified upload of the
    /// same bytes attaches again (section 10.3 step 2).
    ///
    /// The step holds the content id lock while it waits for the fence. No
    /// holder of a fence waits for a database lock, so this cannot form a
    /// cycle. It reads no provider clock.
    fn detach_missing(
        &self,
        content_id: ContentId,
        generation: GenerationId,
        fence: &Fencer,
        missing: &MissingCheck,
    ) -> impl Future<Output = Result<MissingOutcome, StorageError>> + Send;

    /// Content ids with an account hold that has passed by `clock`, at
    /// most `limit`. A hint for [`reclaim_holds`](Self::reclaim_holds),
    /// which checks again under the lock.
    fn expired_holds(
        &self,
        clock: UnixTime,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<ContentId>, StorageError>> + Send;

    /// Removes the account holds on `content_id` that have passed. Takes
    /// the content id lock, then reads the provider clock, and removes
    /// only holds whose retain until has passed at that reading. Every
    /// step that raises a hold holds the same lock, so a removal never
    /// removes a hold that a concurrent lease or upload extended. Returns
    /// how many holds it removed.
    fn reclaim_holds(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<u64, StorageError>> + Send;

    /// Section 11: what the provider serves for `content_id` at the
    /// provider clock, if anything. Only an attached generation of a live
    /// object that is not delisted is served. Serving need not store the
    /// clock reading. A refusal because the object is no longer live stores
    /// it, so the object is never served again. A step that committed before
    /// the call is seen; the call need not wait for one that has not.
    fn serving(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<Option<Served>, StorageError>> + Send;

    /// Removes every revocation whose grant's completion deadline has
    /// passed by the provider clock, which it reads and stores in the same
    /// step. From that reading on, a reservation and step 2 refuse the
    /// grant as expired, so the revocation is no longer needed. Returns how
    /// many it removed.
    fn remove_revocations(
        &self,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<u64, StorageError>> + Send;

    /// Notes the provider clock, which it reads and stores in the same
    /// step, as the first-seen time of every account on the list of ended
    /// accounts that had none when it read the list before its clock, and
    /// removes every entry first seen at least
    /// [`ENDING_KEPT_SECS`](crate::rules::ENDING_KEPT_SECS) before the
    /// reading. From that reading on, check 3 of section 10.4
    /// refuses every lease the hub signed for the account before it ended
    /// it, so the entry is no longer needed. Returns how many it removed.
    fn remove_endings(
        &self,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<u64, StorageError>> + Send;

    /// The next `limit` objects whose retain until passed by `clock`, in
    /// ascending order of retain until and content id, starting after
    /// `after`. Paging moves past objects that wait for a renewal. The
    /// decision checks each object again under the lock.
    fn deletion_candidates(
        &self,
        clock: UnixTime,
        after: Option<(UnixTime, ContentId)>,
        limit: u32,
    ) -> impl Future<Output = Result<CandidatePage, StorageError>> + Send;

    /// Section 10.4 "Deleting", the decision, and "Removing a retain until
    /// without an object". Takes the content id lock, then reads the
    /// provider clock, and if the object is not live removes the retain
    /// until, detaches the attached generation and lists it for deletion.
    fn decide_deletion(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<Decision, StorageError>> + Send;

    /// Section 10.4: the list of generations to delete, in ascending
    /// order, at most `limit`, starting after `after`. Paging by the last
    /// id seen moves past entries that stay on the list because their
    /// deletion failed.
    fn generations_to_delete(
        &self,
        after: Option<GenerationId>,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<GenerationId>, StorageError>> + Send;

    /// Whether a generation is attached to any content id. The cleanup
    /// never deletes an attached generation.
    fn generation_attached(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Removes a generation from the list once its bytes are deleted.
    fn forget_generation(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Grant ids whose records may be removed by `clock`, at most `limit`.
    /// A hint: the removal checks again under the lock.
    fn removable_records(
        &self,
        clock: UnixTime,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<GrantId>, StorageError>> + Send;

    /// Section 10.3 "Removing a record". Takes the grant id lock, then
    /// reads the provider clock, and removes the record only if the clock
    /// is at or after the completion deadline. A reserved record's staged
    /// generation goes on the list of generations to delete in the same
    /// step.
    ///
    /// Before it commits the removal of a reserved record, it takes the
    /// backend fence of the staged generation with `try_fence` and holds
    /// it until the commit, for the reason
    /// [`release_reservation`](Self::release_reservation) gives. It never
    /// waits for the fence: the step holds the provider clock, and every
    /// step that reads the clock would wait behind it. If the fence is
    /// held, it changes nothing and returns [`RemovalOutcome::Busy`].
    fn remove_record(
        &self,
        grant_id: GrantId,
        system: &dyn SystemClock,
        try_fence: &TryFencer,
    ) -> impl Future<Output = Result<RemovalOutcome, StorageError>> + Send;

    /// Section 10.4 "Delisting comes first" and section 16. Takes the
    /// content id lock, puts the content id on the delist list, removes its
    /// retain until and detaches its generation, which it returns for
    /// deletion.
    fn delist(
        &self,
        content_id: ContentId,
    ) -> impl Future<Output = Result<Option<GenerationId>, StorageError>> + Send;

    /// The stored delist feed. If none is stored, because the cursor was
    /// lost or never stored, stores and returns cursor 0, with the provider
    /// clock as the time the alert counts from.
    fn delist_feed(
        &self,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<DelistFeed, StorageError>> + Send;

    /// Stores the cursor of a verified page, section 16.3, after every
    /// delisting of the page is durable. Moves the cursor from `after` to
    /// `next` only if it still is `after`, so a cursor that another
    /// process moved on, or that an operator reset, is kept. Raises the
    /// time the alert counts from to `fresh_at` in any case. Returns
    /// whether the stored cursor is `next` now.
    fn advance_delist_cursor(
        &self,
        after: u64,
        next: u64,
        fresh_at: UnixTime,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Sets the stored cursor to 0, when an operator orders recovery
    /// (section 7.1 of the HTTP binding).
    fn reset_delist_cursor(&self) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// How much `account` uses: the sizes that its live holds charge at
    /// the provider clock, the bytes and number of its uploads that hold a
    /// reservation, and the bytes of those that completed step 1 and wait
    /// for step 2. An upload of an object that a live hold of the account
    /// with the same size charges, or that another pending upload of the
    /// account with the same content id and size counts, counts as an
    /// upload and adds no bytes.
    ///
    /// An account holds an object through the upload hold of an upload
    /// under its grant and through a lease that names it. A hold charges
    /// the size it was admitted with, also while the object is absent, so
    /// that the capacity stays reserved for an upload of the same bytes. A
    /// hold ends at its retain until plus the clock skew, as an object
    /// does. The clock is read from `system` and the stored value, and not
    /// stored.
    fn account_usage(
        &self,
        account: AccountId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<AccountUsage, StorageError>> + Send;

    /// The usage of `account` as it would be with a new upload of
    /// `content_id` of `size` bytes reserved, counted as the reservation
    /// counts it: from one snapshot and one provider clock reading, which
    /// is not stored. The upload adds no bytes if a live hold of the
    /// account with that size, or another of its pending uploads of the
    /// same content id and size, covers it. `uploads` does not count the
    /// new upload. A check before a grant uses it; the reservation decides.
    fn upload_usage(
        &self,
        account: AccountId,
        content_id: ContentId,
        size: u64,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<AccountUsage, StorageError>> + Send;

    /// Whether a hold of `account` on `content_id` is live at the provider
    /// clock, which is not stored.
    fn holds(
        &self,
        account: AccountId,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Whether the content id is on the delist list, section 10.3 step 3.
    fn is_delisted(
        &self,
        content_id: ContentId,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;

    /// Whether the hub lets nobody download the object for now
    /// ([`PgStateStore::withheld_by`]).
    fn is_withheld(
        &self,
        content_id: ContentId,
    ) -> impl Future<Output = Result<bool, StorageError>> + Send;
}
