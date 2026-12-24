//! Accepting leases, sections 10.4 and 10.5.

use ws_protocol::{
    ContentId, LeaseAcknowledgement, ObjectState, SignedLease, StructureType, UnixTime,
};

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
    ///    Then checks that the provider stores for the lease's account, by
    ///    its [`UploadPolicy`](crate::UploadPolicy).
    /// 2. In one atomic step: takes the locks of every listed content id in
    ///    ascending order, checks under them that the backend has a file
    ///    of the recorded length for each attached generation, takes the
    ///    lock of the lease's account, reads the provider clock, checks at
    ///    that reading that the key source still lets the signing key sign
    ///    leases (section 12), checks the lease again by checks 3 and 4,
    ///    refuses it if the hub ended its account at this provider (rule 6
    ///    of the state store), admits the new holds of the lease's
    ///    account against its byte limit, raises each retain until to the
    ///    lease's, and decides each state. An object whose file is missing
    ///    or has another length counts as absent for the admission and the
    ///    state. If the lease is applied, its generation is detached in the
    ///    same step; a refused lease changes nothing. The step is durable
    ///    when it returns.
    /// 3. For each object decided present, checks again that the backend
    ///    has a file of the recorded length for its generation, for a loss
    ///    after the step. If the file is missing or has the wrong length,
    ///    the provider reconciles that generation under its fence and
    ///    reports the object absent. Reconciliation detaches the
    ///    generation only if it is still attached and the file still fails
    ///    the check.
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
    /// - [`Refusal::AccountNotServed`] if the provider does not store for
    ///   the lease's account, checked in step 1, or if the hub ended the
    ///   account at this provider and the provider still keeps it on its
    ///   list of ended accounts (rule 6 of the state store), checked in
    ///   step 2. Nothing changed.
    /// - [`Refusal::StorageFull`] if the lease's new holds would take its
    ///   account above the byte limit of the provider's
    ///   [`UploadPolicy`](crate::UploadPolicy), counting pending uploads and
    ///   the capacity its holds reserve for absent objects. Nothing changed.
    /// - [`ProviderError::Storage`] if the state store or the check of the
    ///   served accounts fails.
    ///
    /// The steps run in a task of their own, which finishes even if this
    /// future is dropped.
    pub async fn accept_lease(
        &self,
        lease_envelope: &[u8],
    ) -> Result<LeaseAcknowledgement, ProviderError> {
        self.check_recovered()?;
        let envelope = lease_envelope.to_vec();
        let outcome = self
            .detached(move |p| async move { p.accept_lease_now(&envelope, false).await })
            .await??;
        match outcome {
            Conditional::Applied(acknowledgement) => Ok(acknowledgement),
            Conditional::NotApplied { .. } => Err(ProviderError::Storage(StorageError::Corrupt(
                "an unconditional lease was not applied",
            ))),
        }
    }

    /// Accepts a lease only if every object it lists is present, for a
    /// hub in the same process. This is not an operation of the protocol
    /// or of the HTTP binding: the hosted hub uses it at registration, so
    /// that a registration refused for a missing object leaves no hold.
    ///
    /// It runs the steps of [`accept_lease`](Self::accept_lease), with one
    /// more check in the atomic step, before anything changes: each object
    /// must be attached, live and not delisted, and the backend must have
    /// a file of its recorded length. If any object fails the check, the
    /// atomic step records only the clock reading. Afterward, the provider
    /// reconciles the missing or wrong-length files of live, non-delisted
    /// candidates under their generation fences, then returns
    /// [`Conditional::NotApplied`] with the absent content ids. Otherwise
    /// the lease is applied as `accept_lease` applies it and its
    /// acknowledgement reports every object present: the decision the
    /// atomic step committed. Step 3 of `accept_lease` does not run, so an
    /// applied lease is never reported with an absent object.
    ///
    /// No provider step can detach an object while the atomic step holds
    /// its lock, so the decision holds against every other step of the
    /// provider at that moment. A delisting, an expiry or a file loss
    /// after the decision can make an object unavailable later; the next
    /// lease or download finds it.
    ///
    /// # Errors
    ///
    /// As [`accept_lease`](Self::accept_lease).
    pub async fn accept_lease_if_present(
        &self,
        lease_envelope: &[u8],
    ) -> Result<Conditional, ProviderError> {
        self.check_recovered()?;
        let envelope = lease_envelope.to_vec();
        self.detached(move |p| async move { p.accept_lease_now(&envelope, true).await })
            .await?
    }

    async fn accept_lease_now(
        &self,
        lease_envelope: &[u8],
        require_present: bool,
    ) -> Result<Conditional, ProviderError> {
        let signed = SignedLease::from_bytes(lease_envelope)?;
        let clock = self.provider_clock().await?;
        let signer = signed.signer_key_id();
        let key = self
            .inner
            .keys
            .hub_grant_key(&signer, StructureType::Lease, clock)
            .ok_or_else(|| signed.refusal_without_key())?;
        let lease = signed.verify(&key, &self.inner.id, clock)?;
        hook!(self.inner.hooks, LeaseVerified);

        let contents = lease.contents();
        let policy = &self.inner.options.uploads;
        policy.check_served(contents.account()).await?;
        let retain_until = contents.retain_until().unwrap_or(UnixTime::NEVER);
        let eligible = |now: UnixTime| self.signer_eligible(&signer, StructureType::Lease, now);
        let limits = policy.limits();
        let request = LeaseRequest {
            account: contents.account(),
            objects: contents.objects(),
            issued_at: contents.issued_at(),
            retain_until,
            limits: &limits,
            require_present,
        };
        let missing = self.missing_check();
        let outcome = self
            .inner
            .state
            .accept_lease(&request, &eligible, &*missing, &self.inner.clock)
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
                hook!(self.inner.hooks, LeaseApplied);
                // A conditional lease reports the decision its atomic step
                // committed: every object was present at that decision. A
                // loss after it is found by the next lease or download.
                if !require_present {
                    // Present was decided from the attached generation. If
                    // the file is missing or has the wrong length, the
                    // provider reconciles that generation under its fence
                    // and reports the object absent. Reconciliation
                    // detaches the generation only if it is still attached
                    // and the file still fails the check.
                    let files: Vec<_> = attached.iter().copied().flatten().collect();
                    let missing = self.bytes_missing(&files).await?;
                    let decided = attached.iter().enumerate();
                    let decided = decided.filter_map(|(i, file)| file.map(|(id, _)| (i, id)));
                    for ((i, generation), missing) in decided.zip(missing) {
                        if missing {
                            self.reconcile_missing(contents.objects()[i], generation)
                                .await?;
                            states[i] = ObjectState::Absent;
                        }
                    }
                }
                Ok(Conditional::Applied(LeaseAcknowledgement::new(
                    &lease, states,
                )?))
            }
            LeaseOutcome::NotAllPresent { absent, missing } => {
                for (i, generation) in missing {
                    self.reconcile_missing(contents.objects()[i], generation)
                        .await?;
                }
                Ok(Conditional::NotApplied {
                    absent: absent.iter().map(|&i| contents.objects()[i]).collect(),
                })
            }
            LeaseOutcome::Limited => Err(Refusal::StorageFull.into()),
            LeaseOutcome::Expired => Err(ws_protocol::Error::Expired.into()),
            LeaseOutcome::AccountEnded => Err(Refusal::AccountNotServed.into()),
            LeaseOutcome::KeyRetired => Err(ws_protocol::Error::WrongSigner.into()),
        }
    }
}

/// What [`Provider::accept_lease_if_present`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conditional {
    /// Every object was present, and the lease is applied. The
    /// acknowledgement reports every object present.
    Applied(LeaseAcknowledgement),
    /// These objects are absent, and nothing was applied.
    NotApplied {
        /// The absent content ids, in the lease's order.
        absent: Vec<ContentId>,
    },
}
