//! Accepting leases, sections 10.4 and 10.5.

use ws_protocol::{LeaseAcknowledgement, ObjectState, SignedLease, StructureType, UnixTime};

use super::Provider;
use crate::hooks::hook;
use crate::state::{LeaseOutcome, LeaseRequest};
use crate::{
    KeySource, ProviderError, Refusal, StateStore, StorageBackend, StorageError, SystemClock,
};

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Accepts a lease and returns the acknowledgement to send, section
    /// 10.4 "Accepting a lease".
    ///
    /// 1. Verifies the lease envelope by section 6.2 with the hub grant
    ///    key, and checks 1 to 4 of section 10.4, at the provider clock.
    /// 2. In one atomic step: takes the locks of every listed content id in
    ///    ascending order, reads the provider clock, checks at that reading
    ///    that the key source still lets the signing key sign leases
    ///    (section 12), checks the lease again by checks 3 and 4, admits
    ///    the new holds of the lease's account against its byte limit,
    ///    raises each retain until to the lease's, and decides each state.
    ///    The step is durable when it returns.
    /// 3. For each object decided present, checks that the backend has the
    ///    bytes of its generation. One whose bytes are gone is detached
    ///    under its fence and reported absent.
    /// 4. Returns the acknowledgement of section 10.5 with those states.
    ///    Encode it with [`LeaseAcknowledgement::to_bytes`].
    ///
    /// # Errors
    ///
    /// - [`ProviderError::NotRecovered`] before [`recover`](Self::recover).
    /// - [`Refusal::Protocol`](crate::Refusal::Protocol) with the code of
    ///   the failed check of sections 6.2 and 10.4, including
    ///   `wrong_signer` if the signing key may no longer sign leases at the
    ///   reading of step 2, and `expired` if check 3 or 4 fails at step 2.
    /// - [`Refusal::StorageFull`] if the lease's new holds would take its
    ///   account above the byte limit of the provider's
    ///   [`UploadPolicy`](crate::UploadPolicy), counting pending uploads and
    ///   the capacity its holds reserve for absent objects. Nothing changed.
    /// - [`ProviderError::Storage`] if the state store fails.
    ///
    /// The steps run in a task of their own, which finishes even if this
    /// future is dropped.
    pub async fn accept_lease(
        &self,
        lease_envelope: &[u8],
    ) -> Result<LeaseAcknowledgement, ProviderError> {
        self.check_recovered()?;
        let envelope = lease_envelope.to_vec();
        self.detached(move |p| async move { p.accept_lease_now(&envelope).await })
            .await?
    }

    async fn accept_lease_now(
        &self,
        lease_envelope: &[u8],
    ) -> Result<LeaseAcknowledgement, ProviderError> {
        let signed = SignedLease::from_bytes(lease_envelope)?;
        let clock = self.provider_clock().await?;
        let signer = signed.signer_key_id();
        let key = self
            .inner
            .keys
            .hub_grant_key(&signer, StructureType::Lease, clock);
        let lease = signed.verify(&key.key, &self.inner.id, clock)?;
        hook!(self.inner.hooks, LeaseVerified);

        let contents = lease.contents();
        let retain_until = contents.retain_until().unwrap_or(UnixTime::NEVER);
        let eligible = |now: UnixTime| self.signer_eligible(&signer, StructureType::Lease, now);
        let limits = self.inner.options.uploads.limits();
        let request = LeaseRequest {
            account: contents.account(),
            objects: contents.objects(),
            issued_at: contents.issued_at(),
            retain_until,
            limits: &limits,
        };
        let outcome = self
            .inner
            .state
            .accept_lease(&request, &eligible, &self.inner.clock)
            .await?;
        match outcome {
            LeaseOutcome::Accepted {
                mut states,
                attached,
                ended,
            } => {
                // Objects that the step deleted because they were no
                // longer live: this task sets the end signals of their
                // open downloads in this provider instance.
                for generation in ended {
                    self.objects_ended(generation);
                }
                // Present was decided from the attached generation. A
                // generation whose bytes are gone is detached here, under
                // its fence, and its object reported absent, so that the
                // hub asks for it again and a new upload replaces it.
                for (i, generation) in attached.iter().enumerate() {
                    let Some(generation) = *generation else {
                        continue;
                    };
                    match self.inner.backend.size(generation).await {
                        Ok(_) => {}
                        Err(StorageError::MissingGeneration(_)) => {
                            self.reconcile_missing(contents.objects()[i], generation)
                                .await?;
                            states[i] = ObjectState::Absent;
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok(LeaseAcknowledgement::new(&lease, states)?)
            }
            LeaseOutcome::Limited => Err(Refusal::StorageFull.into()),
            LeaseOutcome::Expired => Err(ws_protocol::Error::Expired.into()),
            LeaseOutcome::KeyRetired => Err(ws_protocol::Error::WrongSigner.into()),
        }
    }
}
