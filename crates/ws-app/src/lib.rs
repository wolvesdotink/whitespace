//! The composition root of the Whitespace backend.
//!
//! [`registry`] lists every module of the product. The API server and the
//! worker both build their [`ModuleRegistry`] from it, so the two processes
//! always agree on which modules, migrations and subscriptions exist.
//!
//! The process setup that every binary shares lives in [`ws_process`] and
//! is re-exported here: configuration from environment variables
//! ([`config`]), logging ([`init_logging`]), the database pool
//! ([`connect`]) and shutdown on SIGTERM or Ctrl-C
//! ([`listen_for_shutdown`]).
//!
//! # Migrations
//!
//! Both processes run [`ModuleRegistry::migrate`] at startup, before they
//! do any work. The migration runner holds a Postgres advisory lock, so when
//! both start at once one applies the migrations and the other waits, then
//! finds nothing left to do. Either process can start first, and neither
//! ever runs against a schema older than its code.

pub mod config;
pub mod legal;
pub mod open_parts;
pub mod payments;

pub use ws_process::{connect, init_logging, listen_for_shutdown};

use std::sync::Arc;

use sqlx::PgPool;
use time::OffsetDateTime;
use ws_core::{Agreements, AppState, ModuleRegistry, MonthsMoney, PartsMoney, Program};

use crate::legal::LegalTexts;

/// This process as the program `name`, started now, whose settings open
/// `open_parts`: see [`open_parts::OpenParts::names`].
pub fn this_program(name: &'static str, open_parts: Vec<&'static str>) -> Program {
    Program {
        name,
        host: ws_process::host(),
        version: ws_process::VERSION,
        started: OffsetDateTime::now_utc(),
        open_parts,
    }
}

/// Builds the registry with every module of the product.
///
/// Fails only on a programming mistake in a module, such as a duplicate
/// name or a malformed migration list, so callers treat an error as fatal.
pub fn registry() -> Result<ModuleRegistry, ws_core::Error> {
    registry_with_email(None)
}

/// [`registry`] with `email_key` for the email addresses of accounts, or none
/// on a hub that keeps no addresses.
///
/// # Errors
///
/// As [`registry`].
pub fn registry_with_email(
    email_key: Option<ws_identity::EmailKey>,
) -> Result<ModuleRegistry, ws_core::Error> {
    registry_with(
        ws_identity::Identity::new().with_email_key(email_key),
        ws_costs::Costs::new(),
        ws_organisations::Organisations::new(),
    )
}

/// [`registry`] with `identity` as the module of the accounts, `costs` as that
/// of the costs, such as one on a test clock, and `organisations` as that of
/// the organisations, such as one that contacts no website.
///
/// # Errors
///
/// As [`registry`].
pub fn registry_with(
    identity: ws_identity::Identity,
    costs: ws_costs::Costs,
    organisations: ws_organisations::Organisations,
) -> Result<ModuleRegistry, ws_core::Error> {
    let mut registry = ModuleRegistry::new();

    // Register each feature module here, one `register` call per module.
    // Registration order is the order in which migrations run, so append
    // new modules at the end and never reorder existing ones.
    registry.register(identity)?;
    registry.register(ws_profiles::Profiles::new())?;
    registry.register(social())?;
    registry.register(ws_posts::Posts::new())?;
    registry.register(ws_media::Media::new())?;
    registry.register(ws_directory::Directory::new())?;
    registry.register(costs)?;
    registry.register(ws_comments::Comments::new())?;
    registry.register(ws_staff::Staff::new())?;
    registry.register(ws_stories::Stories::new())?;
    registry.register(moderation())?;
    registry.register(ws_notifications::Notifications::new())?;
    registry.register(organisations)?;
    registry.register(ws_projects::Projects::new())?;
    registry.register(ws_messaging::Messaging::new())?;
    registry.register(ws_payments::Payments::new())?;
    registry.register(ws_collaborations::Collaborations::new())?;

    Ok(registry)
}

/// The state the dispatcher runs event handlers with, and the worker runs
/// the modules' tasks with: the pool and the identity module's account
/// standing, which a handler that writes data about an account locks first
/// (see `ws_core::erase_account`), and for the review of comments the
/// identity module's hub clock, the social module's block check, which the
/// comments module's handler of a block asks too, and the posts module's
/// published posts, and for the end of an organisation without an owner the
/// identity module's accounts of organisations,
/// and for the money of an organisation and its owners' notifications the
/// organisations module's answer who owns one and whether its page is public,
/// for the open payments to a project the projects module's answer whether a
/// moderator removed its page,
/// for the notification of a mention the stories module's published stories,
/// for a push about something new the modules' answers that the list of
/// notifications asks for,
/// and for the delisting of a removed post's media and the deletion of what
/// a deleted post or story named the answers of the posts and the stories
/// module which manifests they name, for the removal of ended stories
/// the moderation module's answer which of them a case needs and the
/// collaborations module's drafts, which take the last numbers of a part, and
/// for the places with posts the identity module's answer whose posts everybody
/// reads, and for the moderation module's hourly round, which lets authors
/// read the removals that waited, what every decision asks for: the identity
/// module's suspensions and the profiles module's published profiles.
///
/// It holds no comment reviewer: the worker adds the one its settings name
/// ([`config::comment_reviewer`]). Without one, the review of comments
/// does nothing and comments wait. It holds no `ws_core::PushProvider`: both
/// binaries add those of [`config::PushSenders`]. It holds no
/// `ws_payments::PaymentService` either: both add the one of
/// [`payments::Payments`], if the settings name a provider. And none of the
/// closed parts is open in it: both open those of [`open_parts::OpenParts`].
pub fn handler_state(pool: PgPool) -> AppState {
    AppState::new(pool)
        .with_account_standing(ws_identity::IdentityDirectory::new())
        .with_reading_access(ws_identity::IdentityDirectory::new())
        .with_key_directory(ws_identity::IdentityDirectory::new())
        .with_organisation_accounts(ws_identity::IdentityDirectory::new())
        .with_block_check(ws_social::SocialBlockCheck::new())
        .with_published_posts(published_posts())
        .with_published_stories(published_stories())
        .with_manifest_users(manifest_users(ws_identity::IdentityDirectory::new()))
        .with_content_cases(ws_moderation::Cases)
        .with_account_suspension(ws_identity::IdentityDirectory::new())
        .with_published_profiles(ws_profiles::ProfileRecords::new(ws_moderation::Cases))
        .with_media_delisting(ws_media::Delister(manifest_users(
            ws_identity::IdentityDirectory::new(),
        )))
        .with_published_organisations(ws_organisations::OrganisationRecords(Box::new(
            ws_identity::IdentityDirectory::new(),
        )))
        .with_published_projects(ws_projects::PlaceRecords)
        .with_follow_graph(ws_social::SocialGraph::new())
        .with_published_comments(ws_comments::CommentRecords)
        .with_acts_for(ws_organisations::Roles)
        .with_open_invitations(ws_organisations::InvitationRecords)
        .with_project_places(ws_projects::PlaceRecords)
        .with_collaboration_requests(ws_collaborations::RequestRecords)
        .with_collaboration_drafts(ws_collaborations::DraftRecords)
        .with_pages(ws_organisations::OrganisationRecords(Box::new(
            ws_identity::IdentityDirectory::new(),
        )))
        .with_pages(ws_projects::ProjectPages(Box::new(ws_organisations::Roles)))
        .with_extension(agreements())
        .with_extension(parts_money())
}

/// The collaborations module's signed terms. The hub and its worker both hear
/// of charges, and take none for a part without them.
pub fn agreements() -> Agreements {
    let clock = ws_identity::IdentityDirectory::new();
    Agreements(Arc::new(ws_collaborations::SignedParts(clock)))
}

/// The payments module's months of the partnerships.
pub fn months_money() -> MonthsMoney {
    MonthsMoney(Arc::new(ws_payments::PartPayments))
}

/// The payments module's money of the parts.
pub fn parts_money() -> PartsMoney {
    PartsMoney(Arc::new(ws_payments::PartPayments))
}

/// [`handler_state`] with what the settings of both processes hold: the
/// operator's legal texts. Without them the worker asks for no month of a
/// monthly support, since it cannot know whether its giver agreed to the terms
/// of now.
pub fn worker_state(pool: PgPool, texts: Option<LegalTexts>) -> AppState {
    let state = handler_state(pool);
    match texts {
        Some(texts) => texts.publish(state),
        None => state,
    }
}

/// The posts module's published posts, which asks the pages of organisations
/// and projects whether everyone reads a post there.
pub fn published_posts() -> ws_posts::PostsRecords {
    ws_posts::PostsRecords::new(pages())
}

/// The stories module's published stories.
pub fn published_stories() -> ws_stories::StoryRecords {
    ws_stories::StoryRecords::new(
        ws_identity::IdentityDirectory::new(),
        ws_media::MediaRecords,
    )
}

/// Who needs an upload list, by the hub clock of `directory`: posts, stories, the
/// drafts of paid parts and those that an organisation shares.
pub fn manifest_users(directory: ws_identity::IdentityDirectory) -> impl ws_core::ManifestUsers {
    let posts = ws_organisations::DraftManifests(ws_posts::PostsManifests);
    let drafts = ws_collaborations::DraftManifests(posts, ws_moderation::Cases);
    ws_stories::ChainedManifestUsers::new(drafts, directory)
}

/// The social module, whose export asks for the posts, stories and pages.
pub fn social() -> ws_social::Social {
    ws_social::Social::new(published_posts(), published_stories(), pages())
}

/// The moderation module, whose export asks whose pages an account owns and
/// what the review decided of its comments.
pub fn moderation() -> ws_moderation::Moderation {
    let owners = Box::new(ws_identity::IdentityDirectory::new());
    ws_moderation::Moderation::new(
        ws_organisations::OrganisationRecords(owners),
        ws_projects::PlaceRecords,
        ws_comments::CommentRecords,
    )
}

fn pages() -> Vec<Box<dyn ws_core::Pages>> {
    let owners = Box::new(ws_identity::IdentityDirectory::new());
    vec![
        Box::new(ws_organisations::OrganisationRecords(owners)),
        Box::new(ws_projects::ProjectPages(Box::new(ws_organisations::Roles))),
    ]
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;
    use sqlx::postgres::PgConnectOptions;

    /// Without it, comments fails each `social.blocked` and its review.
    #[tokio::test]
    async fn the_handlers_can_ask_about_blocks() {
        let pool = PgPool::connect_lazy_with(PgConnectOptions::new());
        assert!(super::handler_state(pool).block_check().is_some());
    }

    /// Without them, a charge for a part waits, and what it holds never moves.
    #[tokio::test]
    async fn the_worker_knows_the_terms_and_the_money_of_a_part() {
        let pool = PgPool::connect_lazy_with(PgConnectOptions::new());
        let state = super::handler_state(pool);
        assert!(state.extension::<ws_core::Agreements>().is_some());
        assert!(state.extension::<ws_core::PartsMoney>().is_some());
    }

    /// Without it, no place is ever listed as one with posts.
    #[tokio::test]
    async fn the_worker_knows_whose_posts_everybody_reads() {
        let pool = PgPool::connect_lazy_with(PgConnectOptions::new());
        assert!(super::handler_state(pool).reading_access().is_some());
    }

    /// Without them, no push for something new goes out.
    #[tokio::test]
    async fn the_worker_can_read_a_list_of_notifications() {
        let pool = PgPool::connect_lazy_with(PgConnectOptions::new());
        let state = super::handler_state(pool);
        assert!(state.follow_graph().is_some());
        assert!(state.published_comments().is_some());
        assert!(state.acts_for().is_some());
        assert!(state.open_invitations().is_some());
        assert!(state.project_places().is_some());
        assert!(state.collaboration_requests().is_some());
        assert!(state.collaboration_drafts().is_some());
        assert!(state.published_stories().is_some());
        assert_eq!(state.pages().len(), 2);
    }
}
