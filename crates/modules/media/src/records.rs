//! [`ManifestRecords`] for other modules: the receipts of the manifests
//! the hub accepted, the display hints of their images and what the scan
//! found of their videos and sound; [`ConnectedNodes`], the addresses of the
//! nodes people connected; [`PagePictures`], the pictures of pages;
//! [`MessageAttachments`], the sealed attachments of private messages; and
//! [`MediaDelisting`], the hub's delist list.

use sqlx::PgConnection;
use ws_core::{
    AppState, ConnectedNodes, DerivationView, HeldImage, HeldPicture, LookupError, LookupFuture,
    ManifestReceipt, ManifestRecords, ManifestUsers, MatchedImage, MediaDelisting,
    MessageAttachments, NodeAddress, ObjectHints, PagePictures, Recording,
};
use ws_protocol::{AccountId, ContentId, MediaType, ObjectRole, ProviderId};

use crate::error::Failure;
use crate::hosted::HostedMedia;
use crate::known;
use crate::routes::{derivation_views, directory, location};
use crate::store::{self, attachments, nodes, photos, pictures, preserved, previews};

/// The media module's [`ManifestRecords`], [`ConnectedNodes`],
/// [`PagePictures`] and [`MessageAttachments`]. The binary puts it into the
/// [`ws_core::AppState`] with
/// [`with_manifest_records`](ws_core::AppState::with_manifest_records),
/// [`with_connected_nodes`](ws_core::AppState::with_connected_nodes),
/// [`with_page_pictures`](ws_core::AppState::with_page_pictures) and
/// [`with_message_attachments`](ws_core::AppState::with_message_attachments).
///
/// [`lock_manifest`](ManifestRecords::lock_manifest) takes the advisory
/// lock of the manifest id shared: a registration, a deletion and a
/// renewal take it exclusively. The store's module docs give the order of
/// every lock.
#[derive(Debug, Clone, Copy, Default)]
pub struct MediaRecords;

fn lookup(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. }
        | Failure::Problem(_)
        | Failure::SignInRequired
        | Failure::Storage(_) => LookupError::Internal("a manifest lookup was refused"),
    }
}

impl ManifestRecords for MediaRecords {
    fn lock_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>> {
        Box::pin(async move { store::lock_receipt(conn, manifest_id).await.map_err(lookup) })
    }

    fn manifests<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ManifestReceipt)>> {
        Box::pin(async move { store::receipts(conn, manifest_ids).await.map_err(lookup) })
    }

    fn image_for_case<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
        object: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let Some(hosted) = state.extension::<HostedMedia>() else {
                return Ok(None);
            };
            store::image_for_case(state.pool(), hosted, &manifest_id, object)
                .await
                .map_err(lookup)
        })
    }

    fn preview_for_case<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
        original: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let Some(hosted) = state.extension::<HostedMedia>() else {
                return Ok(None);
            };
            previews::of_manifest(state.pool(), hosted, &manifest_id, &original)
                .await
                .map_err(lookup)
        })
    }

    fn image_hints<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ObjectHints>> {
        Box::pin(async move { store::image_hints(conn, manifest_ids).await.map_err(lookup) })
    }

    fn image_versions<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, Vec<u8>)>> {
        Box::pin(async move { photos::served(conn, manifest_ids).await.map_err(lookup) })
    }

    fn recordings<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ContentId, Recording)>> {
        Box::pin(async move { store::recordings(conn, manifest_id).await.map_err(lookup) })
    }

    fn derivations<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
    ) -> LookupFuture<'a, Vec<DerivationView>> {
        Box::pin(async move {
            if state.extension::<HostedMedia>().is_none() {
                return Ok(Vec::new());
            }
            let directory = directory(state).map_err(lookup)?;
            let served = store::derivations(state.pool(), directory, &manifest_id)
                .await
                .map_err(lookup)?;
            // A manifest has one lease, so its derivations have one provider.
            let provider = served.iter().find_map(|derivation| derivation.provider_id);
            let location = location(state, provider).await.map_err(lookup)?;
            Ok(derivation_views(&served, location.as_ref()))
        })
    }

    fn images<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
        account: AccountId,
    ) -> LookupFuture<'a, Vec<HeldImage>> {
        Box::pin(async move {
            if state.extension::<HostedMedia>().is_none() {
                return Ok(Vec::new());
            }
            let directory = directory(state).map_err(lookup)?;
            let served = store::read(state.pool(), directory, &manifest_id, &account).await;
            let Some(served) = served.map_err(lookup)? else {
                return Ok(Vec::new());
            };
            // A manifest has one lease, so its objects have one provider.
            let provider = served.objects.first().map(|object| object.provider_id);
            let location = location(state, provider).await.map_err(lookup)?;
            let image = |object: store::ServedObject| {
                let media_type = MediaType::from_code(object.media_type).ok();
                let media_type = media_type.filter(|kind| kind.is_image())?.mime()?;
                let original = object.role == ObjectRole::Original.code();
                original.then(|| HeldImage {
                    content_id: object.content_id,
                    size: object.size,
                    media_type,
                    locations: location
                        .iter()
                        .filter(|_| object.available())
                        .cloned()
                        .collect(),
                    delisted: object.delisted,
                })
            };
            Ok(served.objects.into_iter().filter_map(image).collect())
        })
    }

    fn delisted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ContentId)>> {
        Box::pin(async move { store::delisted(conn, manifest_ids).await.map_err(lookup) })
    }

    fn matched_images<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<MatchedImage>> {
        Box::pin(async move { known::matched(conn, manifest_id).await.map_err(lookup) })
    }
}

impl ConnectedNodes for MediaRecords {
    fn node_address<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        provider: &'a ProviderId,
    ) -> LookupFuture<'a, Option<NodeAddress>> {
        Box::pin(async move { nodes::address(conn, provider).await.map_err(lookup) })
    }

    fn uploading_accounts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move { nodes::uploading_accounts(conn).await.map_err(lookup) })
    }
}

impl PagePictures for MediaRecords {
    fn held<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        pages: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<HeldPicture>> {
        Box::pin(async move { pictures::held(conn, pages).await.map_err(lookup) })
    }

    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldPicture>> {
        Box::pin(async move { pictures::lock_shown(conn, page).await.map_err(lookup) })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        picture: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let withheld = pictures::withhold(conn, page, picture, case_id).await;
            withheld.map_err(lookup)
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { pictures::lift(conn, page, case_id).await.map_err(lookup) })
    }

    fn end<'a>(&'a self, conn: &'a mut PgConnection, page: &'a AccountId) -> LookupFuture<'a, ()> {
        Box::pin(async move { pictures::end(conn, page).await.map_err(lookup) })
    }

    fn keep<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        picture: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { pictures::keep(conn, picture, case_id).await.map_err(lookup) })
    }

    fn for_case<'a>(
        &'a self,
        state: &'a AppState,
        picture: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let Some(hosted) = state.extension::<HostedMedia>() else {
                return Ok(None);
            };
            let bytes = pictures::for_case(state.pool(), hosted, picture).await;
            bytes.map_err(lookup)
        })
    }
}

impl MessageAttachments for MediaRecords {
    fn uploaded_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        objects: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async move {
            let uploaded = attachments::uploaded_by(conn, account, objects);
            uploaded.await.map_err(lookup)
        })
    }

    fn sealed_for_case<'a>(
        &'a self,
        state: &'a AppState,
        object: ContentId,
        size: u64,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let Some(hosted) = state.extension::<HostedMedia>() else {
                return Ok(None);
            };
            let sealed = attachments::sealed_for_case(state.pool(), hosted, object, size);
            sealed.await.map_err(lookup)
        })
    }

    fn delist<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        objects: &'a [ContentId],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { attachments::delist(conn, objects).await.map_err(lookup) })
    }
}

/// The media module's [`MediaDelisting`], which finds the manifest a post
/// or a story names through the [`ManifestUsers`] in `U`. The binary
/// puts it into the [`ws_core::AppState`] with
/// [`with_media_delisting`](ws_core::AppState::with_media_delisting).
#[derive(Debug, Clone, Copy, Default)]
pub struct Delister<U>(pub U);

impl<U: ManifestUsers> MediaDelisting for Delister<U> {
    fn delist_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::list_media(conn, &self.0, content_id)
                .await
                .map_err(lookup)
        })
    }

    fn keep_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            preserved::keep(conn, &self.0, content_id, case_id)
                .await
                .map_err(lookup)
        })
    }

    fn release_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { preserved::release(conn, case_id).await.map_err(lookup) })
    }

    fn refute_images<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        images: &'a [ContentId],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { known::refute(conn, images).await.map_err(lookup) })
    }
}
