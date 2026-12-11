//! Uploads, section 10.3.

use tracing::warn;
use ws_protocol::{ContentId, ObjectVerifier, SignedGrant, StructureType, UploadGrantFields};

use super::Provider;
use crate::hooks::hook;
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
/// breaks off. Dropping an upload that is still open aborts it in the
/// background, if a Tokio runtime is running.
pub struct Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    provider: Provider<B, S, K, C>,
    grant: UploadGrantFields,
    upload_id: UploadId,
    generation: GenerationId,
    writer: Option<B::Writer>,
    verifier: ObjectVerifier,
    /// False once `finish` or `abort` took over the cleanup.
    open: bool,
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
    ///    checks the cut-off of a retired signing key (section 12) and the
    ///    completion deadline at that reading.
    ///
    /// # Errors
    ///
    /// - [`ProviderError::NotRecovered`] before [`recover`](Self::recover).
    /// - [`Refusal::Protocol`] with the code of the failed check of
    ///   sections 6.2 and 10.2, `size_mismatch` for a declared length
    ///   other than the grant's size, `wrong_signer` if the grant's
    ///   retired signing key reached its cut-off by the provider clock read
    ///   when reserving, and `expired` if the grant expired by that
    ///   reading.
    /// - [`Refusal::Delisted`] and [`Refusal::GrantInUse`].
    /// - [`ProviderError::Storage`] if the state store or backend fails.
    pub async fn start_upload(
        &self,
        grant_envelope: &[u8],
        declared_len: Option<u64>,
    ) -> Result<Upload<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        let signed = SignedGrant::from_bytes(grant_envelope)?;
        let clock = self.provider_clock().await?;
        let key = self.inner.keys.hub_grant_key(
            &signed.signer_key_id(),
            StructureType::UploadGrant,
            clock,
        );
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
        let reservation = Reservation {
            grant_id: grant.id,
            upload_id,
            generation,
            grant_expires_at: grant.expires_at,
            key_until: key.until,
        };
        match self
            .inner
            .state
            .reserve(&reservation, &self.inner.clock)
            .await?
        {
            ReserveOutcome::Reserved => {}
            ReserveOutcome::Expired => return Err(ws_protocol::Error::Expired.into()),
            ReserveOutcome::KeyRetired => return Err(ws_protocol::Error::WrongSigner.into()),
            ReserveOutcome::InUse => return Err(Refusal::GrantInUse.into()),
        }
        hook!(self.inner.hooks, Reserved);

        let writer = match self.inner.backend.create(generation).await {
            Ok(writer) => writer,
            Err(error) => {
                self.release(grant.id, upload_id, generation).await;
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
                self.discard_staged(grant.object, generation).await;
                return Err(Refusal::ReservationLost.into());
            }
            Err(error) => {
                drop(writer);
                self.release(grant.id, upload_id, generation).await;
                return Err(error.into());
            }
        }
        Ok(Upload {
            provider: self.clone(),
            grant,
            upload_id,
            generation,
            writer: Some(writer),
            verifier: ObjectVerifier::new(grant.object, grant.size),
            open: true,
        })
    }

    /// Deletes the reserved record if it still holds this upload and lists
    /// its staged generation for deletion, in one step, then deletes the
    /// generation (section 10.3, after a failed upload). Errors are
    /// logged. A failed deletion leaves the generation on the list for the
    /// next cleanup, and a failed release leaves the record to record
    /// removal or restart recovery, which list the generation themselves.
    async fn release(
        &self,
        grant_id: ws_protocol::GrantId,
        upload_id: UploadId,
        generation: GenerationId,
    ) {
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

    /// Deletes a staged generation that a step listed for deletion.
    async fn discard_listed(&self, generation: GenerationId) {
        self.try_delete_listed(generation).await;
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
    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), ProviderError> {
        if !self.open {
            return Err(Refusal::ReservationLost.into());
        }
        if let Err(error) = self.verifier.update(bytes) {
            self.discard().await;
            return Err(error.into());
        }
        let Some(writer) = self.writer.as_mut() else {
            return Err(Refusal::ReservationLost.into());
        };
        if let Err(error) = writer.append(bytes).await {
            self.discard().await;
            return Err(error.into());
        }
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
    /// # Errors
    ///
    /// - `size_mismatch` or `hash_mismatch` if the bytes do not verify.
    ///   The upload is discarded and the grant stays usable.
    /// - [`Refusal::ReservationLost`] if the reserved record no longer
    ///   holds this upload at step 1, or its staged generation was deleted
    ///   with the record before step 1. Record removal and restart
    ///   recovery do both.
    /// - `expired` if the completion deadline passed at step 1 or step 2.
    /// - [`Refusal::Delisted`] if the content id was delisted meanwhile.
    /// - [`ProviderError::Storage`] if storage fails.
    pub async fn finish(mut self) -> Result<UploadReceipt, ProviderError> {
        // From here on, this function does all cleanup itself.
        self.open = false;
        let verifier = self.verifier.clone();
        let writer = self.writer.take();
        if let Err(error) = verifier.finish() {
            drop(writer);
            self.release().await;
            return Err(error.into());
        }
        hook!(self.provider.inner.hooks, BytesVerified);
        let Some(writer) = writer else {
            return Err(Refusal::ReservationLost.into());
        };
        match writer.make_durable().await {
            Ok(()) => {}
            // Only record removal and restart recovery delete the staged
            // generation of a running upload, and both delete its reserved
            // record first.
            Err(StorageError::MissingGeneration(_)) => {
                self.release().await;
                return Err(Refusal::ReservationLost.into());
            }
            Err(error) => {
                self.release().await;
                return Err(error.into());
            }
        }
        hook!(self.provider.inner.hooks, StagedDurable);

        let provider = &self.provider;
        let state = &provider.inner.state;
        let staged = StagedObject {
            grant_id: self.grant.id,
            generation: self.generation,
            content_id: self.grant.object,
            size: self.grant.size,
            media_type: self.grant.media_type,
            grant_expires_at: self.grant.expires_at,
        };

        // Step 1.
        let completed = state
            .complete_reservation(&staged, self.upload_id, &provider.inner.clock)
            .await;
        let refusal = match completed {
            Ok(CompleteOutcome::Completed) => None,
            Ok(CompleteOutcome::DeadlinePassed) => {
                Some(Refusal::Protocol(ws_protocol::Error::Expired))
            }
            Ok(CompleteOutcome::NoReservation) => Some(Refusal::ReservationLost),
            Err(error) => {
                // Whether the step committed is unknown. Leave the bytes:
                // restart recovery or record removal handles them.
                return Err(error.into());
            }
        };
        if let Some(refusal) = refusal {
            // No record changed. Discard the staged generation.
            provider
                .discard_staged(self.grant.object, self.generation)
                .await;
            return Err(refusal.into());
        }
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
            provider.discard_listed(self.generation).await;
        }
        state.settle_record(self.grant.id, self.generation).await?;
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
    /// valid.
    pub async fn abort(mut self) {
        self.discard().await;
    }

    async fn discard(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        drop(self.writer.take());
        self.release().await;
    }

    async fn release(&self) {
        self.provider
            .release(self.grant.id, self.upload_id, self.generation)
            .await;
    }
}

impl<B, S, K, C> Drop for Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn drop(&mut self) {
        if !self.open {
            return;
        }
        drop(self.writer.take());
        let provider = self.provider.clone();
        let (grant_id, upload_id, generation) = (self.grant.id, self.upload_id, self.generation);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime
                    .spawn(async move { provider.release(grant_id, upload_id, generation).await });
            }
            Err(_) => {
                warn!("an upload was dropped outside a runtime; restart recovery discards it")
            }
        }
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
            .field("generation", &self.generation)
            .field("received", &self.verifier.received())
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}
