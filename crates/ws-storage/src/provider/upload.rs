//! Uploads, section 10.3.

use tokio::task::JoinHandle;
use tracing::warn;
use ws_protocol::{
    ContentId, GrantId, ObjectVerifier, SignedGrant, StructureType, UnixTime, UploadGrantFields,
};

use super::Provider;
use crate::hooks::{hook, on_crash};
use crate::state::{CompleteOutcome, Reservation, ReserveOutcome, ServableOutcome, StagedObject};
use crate::{
    GenerationId, KeySource, ProviderError, Refusal, StagedWriter, StateStore, StorageBackend,
    StorageError, SystemClock, UploadId,
};

/// What a successful upload reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadReceipt {
    /// The content id of the stored object.
    pub content_id: ContentId,
    /// Its size.
    pub size: u64,
    /// Whether this upload's bytes became the attached generation. False
    /// if the provider held the object already; the upload succeeds then
    /// too, section 10.3 step 2.
    pub attached: bool,
}

/// One upload in progress: a reserved grant id and a staged generation.
///
/// Feed the bytes in order with [`write`](Self::write), then call
/// [`finish`](Self::finish), or [`abort`](Self::abort) when the transfer
/// breaks off.
///
/// # Cancellation and drop
///
/// Every future of this type and of [`Provider::start_upload`] may be
/// dropped at any await point.
///
/// - A [`write`](Self::write) that is dropped before it finished leaves
///   the upload in a failed state: the bytes it counted may not all be
///   staged. The next `write` or `finish` discards the upload and fails
///   with [`StorageError::Interrupted`]. No such upload ever completes.
/// - Until step 1 of section 10.3 has completed the reservation, the
///   upload owns the cleanup of its reservation and staged generation.
///   If it is dropped, or a future of `start_upload`, `finish` or `abort`
///   is dropped, before that, it releases the reservation in a task it
///   spawns on the current Tokio runtime. The release deletes the
///   reserved record only if the record still holds this upload, and
///   lists the staged generation for deletion in the same step, so it
///   never touches a completed record. If a backend task that creates the
///   staged generation is still running, the release waits for it first,
///   so no file appears after the cleanup.
/// - The release does not depend on that task. If no runtime runs, or the
///   runtime stops before the task runs, the reserved record still names
///   the staged generation. Record removal, once the grant's completion
///   deadline has passed, and restart recovery list it and delete it.
/// - Once step 1 has completed the reservation, the completed record owns
///   the staged generation. An upload dropped after that leaves it to
///   restart recovery or record removal, which handle it as section 10.3
///   says for a crash after step 1.
pub struct Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    writer: Option<B::Writer>,
    owner: Owner<B, S, K, C>,
    grant: UploadGrantFields,
    verifier: ObjectVerifier,
    /// True from the start of a write until that write finished. A write
    /// dropped in between leaves it set: the verifier may have counted
    /// bytes that never reached the staged generation.
    torn: bool,
}

/// Owns the cleanup of one reservation and its staged generation until
/// the upload hands it over, see [`Upload`].
struct Owner<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    provider: Provider<B, S, K, C>,
    grant_id: GrantId,
    upload_id: UploadId,
    generation: GenerationId,
    /// The backend task that creates the staged generation, while
    /// `start_upload` waits for it.
    creating: Option<JoinHandle<Result<B::Writer, StorageError>>>,
    /// False once the cleanup ran or was handed over.
    armed: bool,
}

impl<B, S, K, C> Owner<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Hands the cleanup over to whoever owns it now: nobody if nothing
    /// was reserved, the completed record after step 1, or the record or
    /// the list of generations to delete after a refused step 1.
    fn hand_over(&mut self) {
        self.armed = false;
    }

    /// Releases the reservation now, see [`Provider::release`]. The owner
    /// stays armed until the release has finished, so a release that is
    /// dropped halfway runs again from `Drop`.
    async fn release(&mut self) {
        if !self.armed {
            return;
        }
        self.provider
            .release(self.grant_id, self.upload_id, self.generation)
            .await;
        self.armed = false;
    }
}

impl<B, S, K, C> Drop for Owner<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let provider = self.provider.clone();
        let creating = self.creating.take();
        let (grant_id, upload_id, generation) = (self.grant_id, self.upload_id, self.generation);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    if let Some(creating) = creating {
                        // A writer the task made is dropped here; its file
                        // exists before the release deletes it.
                        drop(creating.await);
                    }
                    provider.release(grant_id, upload_id, generation).await;
                });
            }
            Err(_) => {
                warn!(
                    %generation,
                    "an upload was dropped outside a runtime; record removal or restart recovery deletes its staged bytes"
                );
            }
        }
    }
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Starts an upload: the steps of section 10.3 before the first byte.
    ///
    /// 1. Verifies the grant envelope by section 6.2 with the hub grant
    ///    key, and the checks of section 10.2, at the provider clock.
    /// 2. If the transport states the length in advance, `declared_len`,
    ///    checks that it equals the grant's size.
    /// 3. Checks that the content id is not on the delist list.
    /// 4. Reserves the grant id. Under the grant id lock it refuses a
    ///    grant id that has a record, then reads the provider clock and
    ///    checks, at that reading, that the key source still lets the key
    ///    that signed the grant sign grants (section 12), and the
    ///    completion deadline.
    ///
    /// Dropping the returned future releases whatever it reserved, see
    /// [`Upload`].
    ///
    /// # Errors
    ///
    /// - [`ProviderError::NotRecovered`] before [`recover`](Self::recover).
    /// - [`Refusal::Protocol`] with the code of the failed check of
    ///   sections 6.2 and 10.2, `size_mismatch` for a declared length
    ///   other than the grant's size, `wrong_signer` if the key that
    ///   signed the grant may no longer sign grants at the provider clock
    ///   read when reserving, and `expired` if the grant expired by that
    ///   reading.
    /// - [`Refusal::Delisted`] and [`Refusal::GrantInUse`].
    /// - [`Refusal::ReservationLost`] if record removal took the record
    ///   while the staged generation was being created.
    /// - [`ProviderError::Storage`] if the state store or backend fails.
    pub async fn start_upload(
        &self,
        grant_envelope: &[u8],
        declared_len: Option<u64>,
    ) -> Result<Upload<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        let signed = SignedGrant::from_bytes(grant_envelope)?;
        let clock = self.provider_clock().await?;
        let signer = signed.signer_key_id();
        let key = self
            .inner
            .keys
            .hub_grant_key(&signer, StructureType::UploadGrant, clock);
        let verified = signed.verify(&key.key, &self.inner.id, clock)?;
        let grant = *verified.contents().fields();
        if declared_len.is_some_and(|len| len != grant.size) {
            return Err(ws_protocol::Error::SizeMismatch.into());
        }
        if self.inner.state.is_delisted(grant.object).await? {
            return Err(Refusal::Delisted.into());
        }
        hook!(self.inner.hooks, GrantVerified);

        let upload_id = UploadId::random()?;
        let generation = GenerationId::random()?;
        // Armed before the reservation: if this future is dropped while
        // the reservation commits, the owner releases it.
        let mut owner = Owner {
            provider: self.clone(),
            grant_id: grant.id,
            upload_id,
            generation,
            creating: None,
            armed: true,
        };
        let reservation = Reservation {
            grant_id: grant.id,
            upload_id,
            generation,
            grant_expires_at: grant.expires_at,
        };
        let eligible =
            |now: UnixTime| self.signer_eligible(&signer, StructureType::UploadGrant, now);
        let refusal = match self
            .inner
            .state
            .reserve(&reservation, &eligible, &self.inner.clock)
            .await
        {
            Ok(ReserveOutcome::Reserved) => None,
            Ok(ReserveOutcome::Expired) => Some(ws_protocol::Error::Expired.into()),
            Ok(ReserveOutcome::KeyRetired) => Some(ws_protocol::Error::WrongSigner.into()),
            Ok(ReserveOutcome::InUse) => Some(Refusal::GrantInUse),
            Err(error) => {
                on_crash!(error, owner.hand_over());
                // Whether the step committed is unknown.
                owner.release().await;
                return Err(error.into());
            }
        };
        if let Some(refusal) = refusal {
            // Nothing was reserved.
            owner.hand_over();
            return Err(refusal.into());
        }
        hook!(self.inner.hooks, Reserved, owner.hand_over());

        let writer = match self.create_staged(&mut owner).await {
            Ok(writer) => writer,
            Err(error) => {
                owner.release().await;
                return Err(error.into());
            }
        };
        // A removal that took the record before the generation existed
        // listed it and may have run its cleanup already, before there was
        // a file to delete. Only a record that still holds this upload
        // after the file exists makes a later removal delete the file.
        match self
            .inner
            .state
            .holds_reservation(grant.id, upload_id)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                drop(writer);
                owner.hand_over();
                self.discard_staged(grant.object, generation).await;
                return Err(Refusal::ReservationLost.into());
            }
            Err(error) => {
                drop(writer);
                owner.release().await;
                return Err(error.into());
            }
        }
        Ok(Upload {
            writer: Some(writer),
            owner,
            grant,
            verifier: ObjectVerifier::new(grant.object, grant.size),
            torn: false,
        })
    }

    /// Creates the owner's staged generation in a task of its own, so that
    /// a creation already under way finishes even if this future is
    /// dropped, and the owner's cleanup can wait for it.
    async fn create_staged(
        &self,
        owner: &mut Owner<B, S, K, C>,
    ) -> Result<B::Writer, StorageError> {
        let provider = self.clone();
        let generation = owner.generation;
        let create = async move { provider.inner.backend.create(generation).await };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return create.await;
        };
        let task = owner.creating.insert(runtime.spawn(create));
        let joined = task.await;
        owner.creating = None;
        joined.unwrap_or(Err(StorageError::Task))
    }

    /// Deletes the reserved record if it still holds this upload and lists
    /// its staged generation for deletion, in one step, then deletes the
    /// generation (section 10.3, after a failed upload). Errors are
    /// logged. A failed deletion leaves the generation on the list for the
    /// next cleanup, and a failed release leaves the record to record
    /// removal or restart recovery, which list the generation themselves.
    async fn release(&self, grant_id: GrantId, upload_id: UploadId, generation: GenerationId) {
        #[cfg(test)]
        self.inner
            .hooks
            .at(crate::hooks::HookPoint::Releasing)
            .await;
        match self
            .inner
            .state
            .release_reservation(grant_id, upload_id)
            .await
        {
            Ok(true) => {
                self.try_delete_listed(generation).await;
            }
            // Whoever took the record owns the generation now.
            Ok(false) => {}
            Err(error) => warn!(%error, "could not delete a reserved grant record"),
        }
    }

    /// Lists a staged generation that no step attached for deletion, then
    /// deletes it. Errors are logged; a listed generation is deleted by the
    /// next cleanup, and one that could not be listed by restart recovery.
    async fn discard_staged(&self, content_id: ContentId, generation: GenerationId) {
        match self
            .inner
            .state
            .discard_generation(content_id, generation)
            .await
        {
            Ok(true) => {
                self.try_delete_listed(generation).await;
            }
            Ok(false) => warn!(%generation, "a staged generation to discard is attached; kept"),
            Err(error) => {
                warn!(%error, %generation, "could not list a staged generation; restart recovery deletes it");
            }
        }
    }
}

impl<B, S, K, C> Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// The grant this upload runs under.
    pub fn grant(&self) -> &UploadGrantFields {
        &self.grant
    }

    /// Bytes accepted so far.
    pub fn received(&self) -> u64 {
        self.verifier.received()
    }

    /// Stages the next piece of the object.
    ///
    /// As soon as more bytes arrived than the grant's size, the upload
    /// stops and is discarded, section 5.3 step 2 and section 10.3. The
    /// bytes go to the staged generation as they arrive; nothing holds the
    /// whole object in memory.
    ///
    /// # Errors
    ///
    /// `size_mismatch` once the total passes the grant's size, and a
    /// storage error if the backend fails. Either way the upload is
    /// discarded, and the grant can be used again while it is valid.
    /// [`StorageError::Interrupted`] if an earlier write was dropped
    /// before it finished; the upload is discarded then too.
    /// [`Refusal::ReservationLost`] once the upload is discarded.
    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        if self.torn {
            self.discard().await;
            return Err(StorageError::Interrupted.into());
        }
        if self.writer.is_none() {
            return Err(Refusal::ReservationLost.into());
        }
        // Until the append returned, the verifier may be ahead of the
        // staged bytes.
        self.torn = true;
        if let Err(error) = self.verifier.update(bytes) {
            self.discard().await;
            return Err(error.into());
        }
        let appended = match self.writer.as_mut() {
            Some(writer) => writer.append(bytes).await,
            None => Err(StorageError::Interrupted),
        };
        if let Err(error) = appended {
            self.discard().await;
            return Err(error.into());
        }
        self.torn = false;
        Ok(())
    }

    /// Ends the transfer: verifies the bytes by section 5.3, then takes
    /// the durable steps of section 10.3 in order, each durable before the
    /// next.
    ///
    /// 0. Makes the staged generation durable in the backend.
    /// 1. Completes the reservation.
    /// 2. Makes the object servable and starts its upload hold.
    /// 3. Reports success.
    ///
    /// Dropping this future before step 1 completed releases the
    /// reservation; after that, the completed record is handled as after a
    /// crash. See [`Upload`].
    ///
    /// # Errors
    ///
    /// - `size_mismatch` or `hash_mismatch` if the bytes do not verify.
    ///   The upload is discarded and the grant stays usable.
    /// - [`StorageError::Interrupted`] if a write was dropped before it
    ///   finished. The upload is discarded and the grant stays usable.
    /// - [`Refusal::ReservationLost`] if the reserved record no longer
    ///   holds this upload at step 1, or its staged generation was deleted
    ///   with the record before step 1. Record removal and restart
    ///   recovery do both.
    /// - `expired` if the completion deadline passed at step 1 or step 2.
    /// - [`Refusal::Delisted`] if the content id was delisted meanwhile.
    /// - [`ProviderError::Storage`] if storage fails.
    pub async fn finish(mut self) -> Result<UploadReceipt, ProviderError> {
        if self.torn {
            self.discard().await;
            return Err(StorageError::Interrupted.into());
        }
        let Some(writer) = self.writer.take() else {
            return Err(Refusal::ReservationLost.into());
        };
        if let Err(error) = self.verifier.clone().finish() {
            drop(writer);
            self.owner.release().await;
            return Err(error.into());
        }
        hook!(
            self.owner.provider.inner.hooks,
            BytesVerified,
            self.owner.hand_over()
        );
        match writer.make_durable().await {
            Ok(()) => {}
            // Only record removal and restart recovery delete the staged
            // generation of a running upload, and both delete its reserved
            // record first.
            Err(StorageError::MissingGeneration(_)) => {
                self.owner.release().await;
                return Err(Refusal::ReservationLost.into());
            }
            Err(error) => {
                self.owner.release().await;
                return Err(error.into());
            }
        }
        hook!(
            self.owner.provider.inner.hooks,
            StagedDurable,
            self.owner.hand_over()
        );

        let provider = self.owner.provider.clone();
        let state = &provider.inner.state;
        let generation = self.owner.generation;
        let staged = StagedObject {
            grant_id: self.grant.id,
            generation,
            content_id: self.grant.object,
            size: self.grant.size,
            media_type: self.grant.media_type,
            grant_expires_at: self.grant.expires_at,
        };

        // Step 1. The owner stays armed until the step reports. Its
        // release deletes only a record still reserved for this upload,
        // never a completed one, so dropping this future here never
        // deletes a generation that restart recovery may attach.
        let completed = state
            .complete_reservation(&staged, self.owner.upload_id, &provider.inner.clock)
            .await;
        let refusal = match completed {
            Ok(CompleteOutcome::Completed) => None,
            Ok(CompleteOutcome::DeadlinePassed) => {
                Some(Refusal::Protocol(ws_protocol::Error::Expired))
            }
            Ok(CompleteOutcome::NoReservation) => Some(Refusal::ReservationLost),
            Err(error) => {
                on_crash!(error, self.owner.hand_over());
                // Whether the step committed is unknown. The release
                // finds out under the grant id lock.
                self.owner.release().await;
                return Err(error.into());
            }
        };
        if let Some(refusal) = refusal {
            // No record changed. The record, if it still exists, names the
            // generation, and the discard lists it.
            self.owner.hand_over();
            provider.discard_staged(self.grant.object, generation).await;
            return Err(refusal.into());
        }
        // The completed record owns the staged generation now.
        self.owner.hand_over();
        hook!(provider.inner.hooks, Completed);

        // Step 2.
        let outcome = state.make_servable(&staged, &provider.inner.clock).await?;
        hook!(provider.inner.hooks, Servable);
        let result = match outcome {
            ServableOutcome::Attached | ServableOutcome::AttachedBefore => Ok(true),
            ServableOutcome::AlreadyAttached => Ok(false),
            ServableOutcome::DeadlinePassed | ServableOutcome::Discarded => {
                Err(Refusal::Protocol(ws_protocol::Error::Expired))
            }
            ServableOutcome::Delisted => Err(Refusal::Delisted),
        };
        if !matches!(
            outcome,
            ServableOutcome::Attached | ServableOutcome::AttachedBefore
        ) {
            provider.try_delete_listed(generation).await;
        }
        state.settle_record(self.grant.id, generation).await?;
        hook!(provider.inner.hooks, Settled);

        // Step 3.
        let attached = result?;
        Ok(UploadReceipt {
            content_id: self.grant.object,
            size: self.grant.size,
            attached,
        })
    }

    /// Ends the transfer early: discards the staged generation and deletes
    /// the reserved record, so the grant can be used again while it is
    /// valid. Dropping this future before it finished leaves the release
    /// to a background task, see [`Upload`].
    pub async fn abort(mut self) {
        self.discard().await;
    }

    /// Drops the writer and releases the reservation.
    async fn discard(&mut self) {
        drop(self.writer.take());
        self.owner.release().await;
        self.torn = false;
    }
}

impl<B, S, K, C> std::fmt::Debug for Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upload")
            .field("grant", &self.grant)
            .field("generation", &self.owner.generation)
            .field("received", &self.verifier.received())
            .field("torn", &self.torn)
            .field("armed", &self.owner.armed)
            .finish_non_exhaustive()
    }
}
