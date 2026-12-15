//! Uploads, section 10.3.

use ws_protocol::{
    ContentId, ObjectVerifier, SignedGrant, StructureType, UnixTime, UploadGrantFields,
};

use super::{Held, HeldGuard, Provider};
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
/// dropped at any await point, and an `Upload` may be dropped on any
/// thread, inside a Tokio runtime or not.
///
/// - A [`write`](Self::write) that is dropped before it finished leaves
///   the upload in a failed state: the bytes it counted may not all be
///   staged. The next `write` or `finish` discards the upload and fails
///   with [`StorageError::Interrupted`]. No such upload ever completes.
/// - `start_upload`, `finish` and `abort` run their steps in a task of
///   their own, which runs to its end when their future is dropped. A
///   dropped `finish` may still complete the upload and make the object
///   servable; only the receipt is lost. A dropped `start_upload` whose
///   task reserved the grant id releases the reservation in that task.
///   If such a task ends before step 1 took the reservation over or a
///   release settled it, by a panic or because its runtime shuts down,
///   the reservation goes on the provider's cleanup queue, as for a
///   dropped `Upload`.
/// - An `Upload` dropped without `finish` or `abort` puts its reservation
///   on the provider's cleanup queue. The release deletes the reserved
///   record only if it still holds this upload, and lists the staged
///   generation for deletion in the same step, so it never touches a
///   completed record. A drop inside a Tokio runtime starts the release
///   at once. A drop on any other thread leaves it to the next
///   [`Provider::start_upload`], [`Provider::sweep`] or
///   [`Provider::recover`], which drain the queue first. Until then the
///   grant id stays reserved.
/// - If the process stops before the release ran, the reserved record
///   still names the staged generation. Record removal, once the grant's
///   completion deadline has passed, and restart recovery list it and
///   delete it.
pub struct Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    provider: Provider<B, S, K, C>,
    /// The owner of the reservation, until `finish` or a release takes it.
    held: Option<HeldGuard<B, S, K, C>>,
    writer: Option<B::Writer>,
    grant: UploadGrantFields,
    verifier: ObjectVerifier,
    /// True from the start of a write until that write finished. A write
    /// dropped in between leaves it set: the verifier may have counted
    /// bytes that never reached the staged generation.
    torn: bool,
}

impl<B, S, K, C> Drop for Upload<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn drop(&mut self) {
        let Some(guard) = self.take_guard() else {
            return;
        };
        // The guard queues the release.
        drop(guard);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let provider = self.provider.clone();
            runtime.spawn(async move { provider.drain().await });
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
    /// 3. Checks that the provider stores for the grant's account, by its
    ///    [`UploadPolicy`](crate::UploadPolicy), so that a refusal costs no
    ///    reservation.
    /// 4. Checks that the content id is not on the delist list.
    /// 5. Reserves the grant id. Under the grant id lock it refuses a
    ///    grant id that has a record, then, if the account has limits,
    ///    takes the account lock and refuses an upload that would pass
    ///    one, then reads the provider clock and
    ///    checks, at that reading, that the key source still lets the key
    ///    that signed the grant sign grants (section 12), and the
    ///    completion deadline.
    /// 6. Creates the staged generation under the grant id lock, if the
    ///    reserved record still holds this upload.
    ///
    /// Before all that it releases the reservations of dropped uploads,
    /// see [`Upload`]. The steps run in a task of their own; dropping the
    /// returned future releases whatever the task reserved.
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
    /// - [`Refusal::AccountNotServed`], [`Refusal::Delisted`],
    ///   [`Refusal::GrantInUse`] and [`Refusal::RateLimited`], in the order
    ///   of the steps.
    /// - [`Refusal::ReservationLost`] if record removal took the record
    ///   before the staged generation was created.
    /// - [`ProviderError::Storage`] if the state store or backend fails.
    pub async fn start_upload(
        &self,
        grant_envelope: &[u8],
        declared_len: Option<u64>,
    ) -> Result<Upload<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        let envelope = grant_envelope.to_vec();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| StorageError::Task)?;
        let provider = self.clone();
        runtime.spawn(async move {
            let result = provider.set_up(&envelope, declared_len).await;
            if let Err(Ok(mut upload)) = sender.send(result) {
                // The caller is gone. Nobody else will release this.
                if let Some(guard) = upload.take_guard() {
                    provider.release(guard).await;
                }
            }
            #[cfg(test)]
            provider
                .inner
                .hooks
                .at(crate::hooks::HookPoint::SetupEnded)
                .await;
        });
        // The sender is dropped without a value only if the task panicked
        // or the runtime stopped it.
        receiver.await.map_err(|_| StorageError::Task)?
    }

    /// The steps of [`start_upload`](Self::start_upload), inside its task.
    async fn set_up(
        &self,
        envelope: &[u8],
        declared_len: Option<u64>,
    ) -> Result<Upload<B, S, K, C>, ProviderError> {
        self.drain().await;
        let signed = SignedGrant::from_bytes(envelope)?;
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
        let policy = &self.inner.options.uploads;
        if !policy.serves(&grant.account) {
            return Err(Refusal::AccountNotServed.into());
        }
        if self.inner.state.is_delisted(grant.object).await? {
            return Err(Refusal::Delisted.into());
        }
        hook!(self.inner.hooks, GrantVerified);

        let held = Held {
            grant_id: grant.id,
            upload_id: UploadId::random()?,
            generation: GenerationId::random()?,
        };
        // Owns the reservation from before the step that makes it, so no
        // drop of this task can leave a committed reservation unowned.
        let guard = HeldGuard::new(self.clone(), held);
        let reservation = Reservation {
            grant_id: held.grant_id,
            upload_id: held.upload_id,
            generation: held.generation,
            grant_expires_at: grant.expires_at,
            account: grant.account,
            content_id: grant.object,
            size: grant.size,
            limits: policy.limits(),
        };
        let eligible =
            |now: UnixTime| self.signer_eligible(&signer, StructureType::UploadGrant, now);
        let outcome = match self
            .inner
            .state
            .reserve(&reservation, &eligible, &self.inner.clock)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                on_crash!(error, {
                    guard.disarm();
                    return Err(error.into());
                });
                // The step may have committed, for example if the
                // connection broke during the commit. The release takes
                // the grant id lock, so it waits for that transaction if
                // the server still runs it, and then sees its record.
                self.release(guard).await;
                return Err(error.into());
            }
        };
        let refusal: Option<ProviderError> = match outcome {
            ReserveOutcome::Reserved => None,
            ReserveOutcome::Expired => Some(ws_protocol::Error::Expired.into()),
            ReserveOutcome::KeyRetired => Some(ws_protocol::Error::WrongSigner.into()),
            ReserveOutcome::InUse => Some(Refusal::GrantInUse.into()),
            ReserveOutcome::Limited => Some(Refusal::RateLimited.into()),
            // The hub ended the grant's account: the provider no longer
            // stores for it.
            ReserveOutcome::Revoked => Some(Refusal::AccountNotServed.into()),
        };
        if let Some(refusal) = refusal {
            // Nothing was reserved for this upload.
            guard.disarm();
            return Err(refusal);
        }
        // From here the upload owns the reservation. Its drop queues the
        // release.
        let mut upload = Upload {
            provider: self.clone(),
            held: Some(guard),
            writer: None,
            grant,
            verifier: ObjectVerifier::new(grant.object, grant.size),
            torn: false,
        };
        hook!(self.inner.hooks, Reserved, upload.forget_reservation());

        let backend = &self.inner.backend;
        let staged = self
            .inner
            .state
            .stage(
                held.grant_id,
                held.upload_id,
                || backend.fence(held.generation),
                |fence| backend.create(held.generation, fence),
            )
            .await;
        match staged {
            Ok(Some(writer)) => {
                upload.writer = Some(writer);
                Ok(upload)
            }
            Ok(None) => {
                // A removal took the record before the generation existed.
                // It listed the generation, and nothing was created.
                upload.forget_reservation();
                Err(Refusal::ReservationLost.into())
            }
            Err(error) => {
                on_crash!(error, {
                    upload.forget_reservation();
                    return Err(error.into());
                });
                // The record, if it still holds this upload, names the
                // generation. The release lists and deletes it.
                if let Some(guard) = upload.take_guard() {
                    self.release(guard).await;
                }
                Err(error.into())
            }
        }
    }

    /// The steps of [`Upload::finish`] after the bytes verified, inside
    /// its task. `guard` owns the reservation until step 1 took it over or
    /// a release settled it. If this task ends early, by a panic or
    /// because its runtime shuts down, the guard queues the release.
    async fn complete(
        &self,
        guard: HeldGuard<B, S, K, C>,
        writer: B::Writer,
        grant: UploadGrantFields,
    ) -> Result<UploadReceipt, ProviderError> {
        let held = guard.held();
        hook!(self.inner.hooks, BytesVerified, guard.disarm());
        match writer.make_durable().await {
            Ok(()) => {}
            // Only record removal and restart recovery delete the staged
            // generation of a running upload, and both delete its reserved
            // record first.
            Err(StorageError::MissingGeneration(_)) => {
                self.release(guard).await;
                return Err(Refusal::ReservationLost.into());
            }
            Err(error) => {
                self.release(guard).await;
                return Err(error.into());
            }
        }
        hook!(self.inner.hooks, StagedDurable, guard.disarm());

        let state = &self.inner.state;
        let generation = held.generation;
        let staged = StagedObject {
            grant_id: grant.id,
            generation,
            content_id: grant.object,
            size: grant.size,
            media_type: grant.media_type,
            grant_expires_at: grant.expires_at,
            account: Some(grant.account),
        };

        // Step 1.
        let completed = state
            .complete_reservation(&staged, held.upload_id, &self.inner.clock)
            .await;
        let refusal = match completed {
            Ok(CompleteOutcome::Completed) => None,
            Ok(CompleteOutcome::DeadlinePassed) => {
                Some(Refusal::Protocol(ws_protocol::Error::Expired))
            }
            Ok(CompleteOutcome::NoReservation) => Some(Refusal::ReservationLost),
            Err(error) => {
                on_crash!(error, {
                    guard.disarm();
                    return Err(error.into());
                });
                // The step ran to its end, committed or not. The release
                // finds out under the grant id lock, and deletes only a
                // record still reserved for this upload.
                self.release(guard).await;
                return Err(error.into());
            }
        };
        if let Some(refusal) = refusal {
            // Step 1 changed no record. The upload failed: release as
            // after any failed upload. If the record is gone, whoever
            // removed it listed the generation.
            self.release(guard).await;
            return Err(refusal.into());
        }
        // The completed record owns the staged generation now, durably.
        guard.disarm();
        hook!(self.inner.hooks, Completed);

        // Step 2. An attached generation whose file is gone does not keep
        // this verified upload out: the step checks it under the content
        // id lock and detaches it.
        hook!(self.inner.hooks, Attaching);
        let limits = self.inner.options.uploads.limits();
        let missing = self.missing_check();
        let outcome = state
            .make_servable(&staged, &limits, &*missing, &self.inner.clock)
            .await?;
        // A generation the step detached first: this task sets the end
        // signals of its open downloads in this provider instance.
        if let ServableOutcome::Attached {
            detached: Some(generation),
        }
        | ServableOutcome::Limited {
            detached: Some(generation),
        } = outcome
        {
            self.objects_ended(generation);
        }
        hook!(self.inner.hooks, Servable);
        let result = match outcome {
            ServableOutcome::Attached { .. } | ServableOutcome::AttachedBefore => Ok(true),
            ServableOutcome::AlreadyAttached => Ok(false),
            ServableOutcome::DeadlinePassed | ServableOutcome::Discarded => {
                Err(Refusal::Protocol(ws_protocol::Error::Expired))
            }
            ServableOutcome::Delisted => Err(Refusal::Delisted),
            // Section 10 of the binding: an upload over an account's byte
            // limit is a rate limit. Here another account's hold on the
            // same object may be the one that does not fit.
            ServableOutcome::Limited { .. } => Err(Refusal::RateLimited),
            ServableOutcome::Revoked => Err(Refusal::AccountNotServed),
        };
        // Step 2 noted the outcome in the record. A refused or discarded
        // generation is on the list, or was deleted by whoever listed it.
        if !matches!(
            outcome,
            ServableOutcome::Attached { .. } | ServableOutcome::AttachedBefore
        ) {
            self.try_delete_listed(generation).await;
        }
        hook!(self.inner.hooks, Settled);

        // Step 3.
        let attached = result?;
        Ok(UploadReceipt {
            content_id: grant.object,
            size: grant.size,
            attached,
        })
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
    /// Once the bytes verified, the steps run in a task of their own.
    /// Dropping this future then loses only the receipt: the task still
    /// completes the upload or releases the reservation. See [`Upload`].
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
    /// - [`Refusal::RateLimited`] if step 2 would attach the bytes and a
    ///   charge that the attachment makes exceeds an account's byte limit:
    ///   the uploader's, or that of a lease hold another account recorded
    ///   while the object was absent. Nothing is attached and the object
    ///   stays absent. The grant id stays recorded, so a new upload needs
    ///   a new grant.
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
            self.discard().await;
            return Err(error.into());
        }
        let Some(guard) = self.held.take() else {
            return Err(Refusal::ReservationLost.into());
        };
        let grant = self.grant;
        // The guard moves into the task. If the task does not run to its
        // end, because it panicked or its runtime stopped, or never
        // starts, the guard queues the release, whether or not this
        // future still runs.
        self.provider
            .detached(move |p| async move { p.complete(guard, writer, grant).await })
            .await?
    }

    /// Ends the transfer early: discards the staged generation and deletes
    /// the reserved record, so the grant can be used again while it is
    /// valid. The release runs in a task of its own, which finishes even
    /// if this future is dropped. See [`Upload`].
    pub async fn abort(mut self) {
        self.discard().await;
    }

    /// Drops the writer and takes the owner of the reservation, so that
    /// dropping the upload releases nothing more.
    fn take_guard(&mut self) -> Option<HeldGuard<B, S, K, C>> {
        drop(self.writer.take());
        self.held.take()
    }

    /// Drops the writer and the reservation without a release, as a crash
    /// would, or because a removal took the record. Returns the
    /// reservation it held.
    fn forget_reservation(&mut self) -> Option<Held> {
        self.take_guard().map(HeldGuard::disarm)
    }

    /// Drops the writer and releases the reservation in a task of its own.
    /// The guard moves into the task, so the release is queued if the task
    /// does not run to its end.
    async fn discard(&mut self) {
        self.torn = false;
        let Some(guard) = self.take_guard() else {
            return;
        };
        // An error here means the task did not end; the guard queued the
        // release then.
        let _ = self
            .provider
            .detached(move |p| async move { p.release(guard).await })
            .await;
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
            .field("received", &self.verifier.received())
            .field("torn", &self.torn)
            .field("held", &self.held)
            .finish_non_exhaustive()
    }
}
