//! What a moderation case reads of an organisation.

use sqlx::PgConnection;
use ws_core::{
    HeldOrganisation, LookupError, LookupFuture, OrganisationStanding, OrganisationWords,
    PublishedOrganisations,
};

use crate::error::Failure;
use crate::store::{Organisation, load};

/// The module's [`PublishedOrganisations`].
#[derive(Debug, Clone, Copy, Default)]
pub struct OrganisationRecords;

fn lookup_error(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. } | Failure::Suspended(_) => {
            LookupError::Internal("a lookup of an organisation was refused")
        }
    }
}

fn words(org: Organisation) -> OrganisationWords {
    OrganisationWords {
        name: org.name,
        description: org.description,
        website: org.website,
        legal_notice: org.legal_notice,
    }
}

impl PublishedOrganisations for OrganisationRecords {
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<OrganisationWords>> {
        Box::pin(async move {
            // Every write of the page locks this row first.
            sqlx::query(
                "SELECT 1 FROM organisations.organisations o
                 WHERE o.id = $1 AND EXISTS (
                     SELECT 1 FROM organisations.verified_websites v WHERE v.organisation = o.id)
                 FOR SHARE OF o",
            )
            .bind(&organisation[..])
            .execute(&mut *conn)
            .await?;
            let found = load(conn, None, organisation).await.map_err(lookup_error)?;
            Ok(found.filter(Organisation::shown).map(words))
        })
    }

    fn held_organisation<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<HeldOrganisation>> {
        Box::pin(async move {
            let found = load(conn, None, organisation).await.map_err(lookup_error)?;
            Ok(found.map(|org| HeldOrganisation {
                standing: if org.shown() {
                    OrganisationStanding::Shown
                } else {
                    OrganisationStanding::Unverified
                },
                words: words(org),
            }))
        })
    }
}
