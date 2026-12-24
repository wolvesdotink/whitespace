//! The `Module` trait and the registry that assembles modules into an app.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use sqlx::PgPool;
use utoipa_axum::router::OpenApiRouter;

use crate::activity::{CollaborationRequests, OpenInvitations, ProjectPlaces};
use crate::auth::RequestVerifier;
use crate::dispatch::Subscription;
use crate::drafts::{CollaborationDrafts, PostDrafts, StoryDrafts};
use crate::export::{AccountExport, ExportHeaderSigner};
use crate::message_tagger::{MessageChecker, MessageTagger};
use crate::migrate::{self, Migration};
use crate::name::{validate_handler_name, validate_module_name, validate_topic};
use crate::organisations::{ActsFor, OrganisationAccounts, VoicesOpen};
use crate::pages::{PageKind, Pages};
use crate::pictures::PagePictures;
use crate::project_members::ProjectFounding;
use crate::push::{MessagePushes, PushKind, PushProvider};
use crate::reading::ReadingAccess;
use crate::record_signer::{DerivationSigner, HubRecordSigner};
use crate::records::{
    AccountStanding, AccountSuspension, BlockCheck, ConnectedNodes, ContentCases, Conversations,
    FollowGraph, HubDirectory, KeyDirectory, KeyRecords, ManifestRecords, ManifestUsers,
    MediaDelisting, MessageAttachments, PublishedComments, PublishedPages, PublishedPosts,
    PublishedProfiles, PublishedStories,
};
use crate::review::CommentReviewer;
use crate::staff::{StaffLog, StaffRequestVerifier};
use crate::task::Task;
use crate::views::{RecentViews, WaitingViews};
use crate::{Error, dispatch};

/// Shared state for route handlers and event handlers.
///
/// Modules publish events with [`publish`](crate::publish) on a transaction
/// they open from [`AppState::pool`]. Routes that require a signed request
/// use the [`RequestVerifier`] through the
/// [`SignedRequest`](crate::SignedRequest) extractor. A module that needs
/// another module's records takes the [`KeyDirectory`], the
/// [`KeyRecords`], the [`FollowGraph`], the [`HubDirectory`], the
/// [`ManifestRecords`], the [`ManifestUsers`] or the [`PublishedPosts`] from here, and a module's own settings, such as a key,
/// travel as an extension of their own type ([`AppState::with_extension`]).
#[derive(Clone)]
pub struct AppState {
    pool: PgPool,
    verifier: Option<Arc<dyn RequestVerifier>>,
    staff_verifier: Option<Arc<dyn StaffRequestVerifier>>,
    staff_log: Option<Arc<dyn StaffLog>>,
    key_directory: Option<Arc<dyn KeyDirectory>>,
    key_records: Option<Arc<dyn KeyRecords>>,
    follow_graph: Option<Arc<dyn FollowGraph>>,
    block_check: Option<Arc<dyn BlockCheck>>,
    open_invitations: Option<Arc<dyn OpenInvitations>>,
    project_places: Option<Arc<dyn ProjectPlaces>>,
    project_founding: Option<Arc<dyn ProjectFounding>>,
    post_drafts: Option<Arc<dyn PostDrafts>>,
    story_drafts: Option<Arc<dyn StoryDrafts>>,
    collaboration_drafts: Option<Arc<dyn CollaborationDrafts>>,
    collaboration_requests: Option<Arc<dyn CollaborationRequests>>,
    account_standing: Option<Arc<dyn AccountStanding>>,
    reading_access: Option<Arc<dyn ReadingAccess>>,
    account_suspension: Option<Arc<dyn AccountSuspension>>,
    acts_for: Option<Arc<dyn ActsFor>>,
    organisation_accounts: Option<Arc<dyn OrganisationAccounts>>,
    pages: Vec<Arc<dyn Pages>>,
    account_exports: Arc<[Arc<dyn AccountExport>]>,
    export_signer: Option<Arc<dyn ExportHeaderSigner>>,
    record_signer: Option<Arc<dyn HubRecordSigner>>,
    derivation_signer: Option<Arc<dyn DerivationSigner>>,
    message_tagger: Option<Arc<dyn MessageTagger>>,
    message_checker: Option<Arc<dyn MessageChecker>>,
    conversations: Option<Arc<dyn Conversations>>,
    message_pushes: Option<Arc<dyn MessagePushes>>,
    message_attachments: Option<Arc<dyn MessageAttachments>>,
    manifest_records: Option<Arc<dyn ManifestRecords>>,
    manifest_users: Option<Arc<dyn ManifestUsers>>,
    published_posts: Option<Arc<dyn PublishedPosts>>,
    published_comments: Option<Arc<dyn PublishedComments>>,
    published_stories: Option<Arc<dyn PublishedStories>>,
    published_profiles: Option<Arc<dyn PublishedProfiles>>,
    published_organisations: Option<Arc<dyn PublishedPages>>,
    published_projects: Option<Arc<dyn PublishedPages>>,
    page_pictures: Option<Arc<dyn PagePictures>>,
    content_cases: Option<Arc<dyn ContentCases>>,
    media_delisting: Option<Arc<dyn MediaDelisting>>,
    hub_directory: Option<Arc<dyn HubDirectory>>,
    connected_nodes: Option<Arc<dyn ConnectedNodes>>,
    comment_reviewer: Option<Arc<dyn CommentReviewer>>,
    push_providers: Arc<HashMap<PushKind, Arc<dyn PushProvider>>>,
    recent_views: Arc<RecentViews>,
    waiting_post_views: Arc<WaitingViews>,
    waiting_story_views: Arc<WaitingViews>,
    extensions: Arc<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
}

impl AppState {
    /// Creates the state around a connection pool, without a request
    /// verifier. Routes that require a signed request then answer 500.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            verifier: None,
            staff_verifier: None,
            staff_log: None,
            key_directory: None,
            key_records: None,
            follow_graph: None,
            block_check: None,
            open_invitations: None,
            project_places: None,
            project_founding: None,
            post_drafts: None,
            story_drafts: None,
            collaboration_drafts: None,
            collaboration_requests: None,
            account_standing: None,
            reading_access: None,
            account_suspension: None,
            acts_for: None,
            organisation_accounts: None,
            pages: Vec::new(),
            account_exports: Arc::new([]),
            export_signer: None,
            record_signer: None,
            derivation_signer: None,
            message_tagger: None,
            message_checker: None,
            conversations: None,
            message_pushes: None,
            message_attachments: None,
            manifest_records: None,
            manifest_users: None,
            published_posts: None,
            published_comments: None,
            published_stories: None,
            published_profiles: None,
            published_organisations: None,
            published_projects: None,
            page_pictures: None,
            content_cases: None,
            media_delisting: None,
            hub_directory: None,
            connected_nodes: None,
            comment_reviewer: None,
            push_providers: Arc::default(),
            recent_views: Arc::new(RecentViews::new()),
            waiting_post_views: Arc::default(),
            waiting_story_views: Arc::default(),
            extensions: Arc::default(),
        }
    }

    /// Sets the verifier that [`SignedRequest`](crate::SignedRequest) uses.
    pub fn with_request_verifier(mut self, verifier: impl RequestVerifier) -> Self {
        self.verifier = Some(Arc::new(verifier));
        self
    }

    /// Sets the verifier that [`StaffRequest`](crate::StaffRequest) uses.
    pub fn with_staff_verifier(mut self, verifier: impl StaffRequestVerifier) -> Self {
        self.staff_verifier = Some(Arc::new(verifier));
        self
    }

    /// Sets the staff log that staff actions are written to.
    pub fn with_staff_log(mut self, log: impl StaffLog) -> Self {
        self.staff_log = Some(Arc::new(log));
        self
    }

    /// Sets the directory of device keys.
    pub fn with_key_directory(mut self, directory: impl KeyDirectory) -> Self {
        self.key_directory = Some(Arc::new(directory));
        self
    }

    /// Sets the records behind the device keys and root keys.
    pub fn with_key_records(mut self, records: impl KeyRecords) -> Self {
        self.key_records = Some(Arc::new(records));
        self
    }

    /// Sets the follow graph.
    pub fn with_follow_graph(mut self, graph: impl FollowGraph) -> Self {
        self.follow_graph = Some(Arc::new(graph));
        self
    }

    /// Sets the source of block checks between accounts.
    pub fn with_block_check(mut self, check: impl BlockCheck) -> Self {
        self.block_check = Some(Arc::new(check));
        self
    }

    /// Sets the source of open invitations to organisations.
    pub fn with_open_invitations(mut self, invitations: impl OpenInvitations) -> Self {
        self.open_invitations = Some(Arc::new(invitations));
        self
    }

    /// Sets the source of invitations to projects and of who owns them.
    pub fn with_project_places(mut self, places: impl ProjectPlaces) -> Self {
        self.project_places = Some(Arc::new(places));
        self
    }

    /// Sets the source of requests to work together.
    pub fn with_collaboration_requests(mut self, requests: impl CollaborationRequests) -> Self {
        self.collaboration_requests = Some(Arc::new(requests));
        self
    }

    /// Sets what makes the project that two accounts agreed on.
    pub fn with_project_founding(mut self, founding: impl ProjectFounding) -> Self {
        self.project_founding = Some(Arc::new(founding));
        self
    }

    /// Sets what checks a draft of a post.
    pub fn with_post_drafts(mut self, drafts: impl PostDrafts) -> Self {
        self.post_drafts = Some(Arc::new(drafts));
        self
    }

    /// Sets what checks a draft of a story.
    pub fn with_story_drafts(mut self, drafts: impl StoryDrafts) -> Self {
        self.story_drafts = Some(Arc::new(drafts));
        self
    }

    /// Sets the source of the drafts that two sides look at.
    pub fn with_collaboration_drafts(mut self, drafts: impl CollaborationDrafts) -> Self {
        self.collaboration_drafts = Some(Arc::new(drafts));
        self
    }

    /// Sets the source of account standings.
    pub fn with_account_standing(mut self, standing: impl AccountStanding) -> Self {
        self.account_standing = Some(Arc::new(standing));
        self
    }

    /// Sets the source of who may read an account's content. Without one, a
    /// route that takes a [`Reader`](crate::Reader) answers 500.
    pub fn with_reading_access(mut self, access: impl ReadingAccess) -> Self {
        self.reading_access = Some(Arc::new(access));
        self
    }

    /// Sets what suspends accounts.
    pub fn with_account_suspension(mut self, suspension: impl AccountSuspension) -> Self {
        self.account_suspension = Some(Arc::new(suspension));
        self
    }

    /// Sets who may act for an organisation. Without it, no organisation
    /// gets a voice key.
    pub fn with_acts_for(mut self, acts_for: impl ActsFor) -> Self {
        self.acts_for = Some(Arc::new(acts_for));
        self
    }

    /// Sets what holds the accounts of organisations. Without it, no
    /// organisation closes.
    pub fn with_organisation_accounts(mut self, accounts: impl OrganisationAccounts) -> Self {
        self.organisation_accounts = Some(Arc::new(accounts));
        self
    }

    /// Adds the pages of one kind that people can follow.
    pub fn with_pages(mut self, pages: impl Pages) -> Self {
        self.pages.push(Arc::new(pages));
        self
    }

    /// Sets the sections of the account export, in bundle order. Usually
    /// [`ModuleRegistry::account_exports`].
    pub fn with_account_exports(mut self, exports: Vec<Arc<dyn AccountExport>>) -> Self {
        self.account_exports = exports.into();
        self
    }

    /// Sets the signer of the headers of sealed exports. Without one, the
    /// export route refuses every export.
    pub fn with_export_signer(mut self, signer: impl ExportHeaderSigner) -> Self {
        self.export_signer = Some(Arc::new(signer));
        self
    }

    /// Sets the signer of publication and comment records, which holds the
    /// hub media key. Without one, a route that would sign answers 500.
    pub fn with_record_signer(mut self, signer: impl HubRecordSigner) -> Self {
        self.record_signer = Some(Arc::new(signer));
        self
    }

    /// Sets the signer of derivation records, which holds the hub media
    /// key. Without one, the media module attaches no derivation.
    pub fn with_derivation_signer(mut self, signer: impl DerivationSigner) -> Self {
        self.derivation_signer = Some(Arc::new(signer));
        self
    }

    /// Sets the tagger of encrypted messages, which holds the hub's franking
    /// key. Without one, the messaging module takes no message.
    pub fn with_message_tagger(mut self, tagger: impl MessageTagger) -> Self {
        self.message_tagger = Some(Arc::new(tagger));
        self
    }

    /// Sets the check of reported messages, which holds the hub's franking
    /// keys. Without one, the moderation module takes no report of messages.
    pub fn with_message_checker(mut self, checker: impl MessageChecker) -> Self {
        self.message_checker = Some(Arc::new(checker));
        self
    }

    /// Sets the source of who is in a conversation.
    pub fn with_conversations(mut self, conversations: impl Conversations) -> Self {
        self.conversations = Some(Arc::new(conversations));
        self
    }

    /// Sets who wakes devices for private messages. Without it, the messaging
    /// module takes no message and hands out no queue.
    pub fn with_message_pushes(mut self, pushes: impl MessagePushes) -> Self {
        self.message_pushes = Some(Arc::new(pushes));
        self
    }

    /// Sets the source of the attachments of private messages.
    pub fn with_message_attachments(mut self, attachments: impl MessageAttachments) -> Self {
        self.message_attachments = Some(Arc::new(attachments));
        self
    }

    /// Sets the records of media manifests.
    pub fn with_manifest_records(mut self, records: impl ManifestRecords) -> Self {
        self.manifest_records = Some(Arc::new(records));
        self
    }

    /// Sets the source of which manifests published posts name.
    pub fn with_manifest_users(mut self, users: impl ManifestUsers) -> Self {
        self.manifest_users = Some(Arc::new(users));
        self
    }

    /// Sets the source of published posts and their accounts.
    pub fn with_published_posts(mut self, posts: impl PublishedPosts) -> Self {
        self.published_posts = Some(Arc::new(posts));
        self
    }

    /// Sets the source of published comments, their writers and posts.
    pub fn with_published_comments(mut self, comments: impl PublishedComments) -> Self {
        self.published_comments = Some(Arc::new(comments));
        self
    }

    /// Sets the source of published stories and their accounts.
    pub fn with_published_stories(mut self, stories: impl PublishedStories) -> Self {
        self.published_stories = Some(Arc::new(stories));
        self
    }

    /// Sets the source of the words of profiles.
    pub fn with_published_profiles(mut self, profiles: impl PublishedProfiles) -> Self {
        self.published_profiles = Some(Arc::new(profiles));
        self
    }

    /// Sets the source of the pages of organisations.
    pub fn with_published_organisations(mut self, organisations: impl PublishedPages) -> Self {
        self.published_organisations = Some(Arc::new(organisations));
        self
    }

    /// Sets the source of the pages of projects.
    pub fn with_published_projects(mut self, projects: impl PublishedPages) -> Self {
        self.published_projects = Some(Arc::new(projects));
        self
    }

    /// Sets the pictures of pages.
    pub fn with_page_pictures(mut self, pictures: impl PagePictures) -> Self {
        self.page_pictures = Some(Arc::new(pictures));
        self
    }

    /// Sets the source of which content a moderation case still needs.
    pub fn with_content_cases(mut self, cases: impl ContentCases) -> Self {
        self.content_cases = Some(Arc::new(cases));
        self
    }

    /// Sets the hub's delist list.
    pub fn with_media_delisting(mut self, delisting: impl MediaDelisting) -> Self {
        self.media_delisting = Some(Arc::new(delisting));
        self
    }

    /// Sets the key directory that signs answers.
    pub fn with_hub_directory(mut self, directory: impl HubDirectory) -> Self {
        self.hub_directory = Some(Arc::new(directory));
        self
    }

    /// Sets the records of the storage nodes people connected.
    pub fn with_connected_nodes(mut self, nodes: impl ConnectedNodes) -> Self {
        self.connected_nodes = Some(Arc::new(nodes));
        self
    }

    /// Sets the reviewer of comments. Without one, comments wait.
    pub fn with_comment_reviewer(mut self, reviewer: impl CommentReviewer) -> Self {
        self.comment_reviewer = Some(Arc::new(reviewer));
        self
    }

    /// Sets the provider that sends wake-ups of its kind. Without one, no
    /// device registers a push target of that kind.
    pub fn with_push_provider(mut self, provider: impl PushProvider) -> Self {
        Arc::make_mut(&mut self.push_providers).insert(provider.kind(), Arc::new(provider));
        self
    }

    /// Adds `value`, found again by its type with [`AppState::extension`].
    /// It replaces an earlier value of the same type. A module defines the
    /// type, so that only it and the binary that sets the value name it.
    pub fn with_extension<T: Any + Send + Sync>(mut self, value: T) -> Self {
        Arc::make_mut(&mut self.extensions).insert(TypeId::of::<T>(), Arc::new(value));
        self
    }

    /// The Postgres pool.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The request verifier, if one is set.
    pub fn request_verifier(&self) -> Option<&dyn RequestVerifier> {
        self.verifier.as_deref()
    }

    /// The staff request verifier, if one is set.
    pub fn staff_verifier(&self) -> Option<&dyn StaffRequestVerifier> {
        self.staff_verifier.as_deref()
    }

    /// The staff log, if one is set.
    pub fn staff_log(&self) -> Option<&dyn StaffLog> {
        self.staff_log.as_deref()
    }

    /// The directory of device keys, if one is set.
    pub fn key_directory(&self) -> Option<&dyn KeyDirectory> {
        self.key_directory.as_deref()
    }

    /// The records behind the device keys and root keys, if set.
    pub fn key_records(&self) -> Option<&dyn KeyRecords> {
        self.key_records.as_deref()
    }

    /// The follow graph, if one is set.
    pub fn follow_graph(&self) -> Option<&dyn FollowGraph> {
        self.follow_graph.as_deref()
    }

    /// The source of block checks between accounts, if one is set.
    pub fn block_check(&self) -> Option<&dyn BlockCheck> {
        self.block_check.as_deref()
    }

    /// The source of open invitations to organisations, if one is set.
    pub fn open_invitations(&self) -> Option<&dyn OpenInvitations> {
        self.open_invitations.as_deref()
    }

    /// The source of invitations to projects and of who owns them, if one is
    /// set.
    pub fn project_places(&self) -> Option<&dyn ProjectPlaces> {
        self.project_places.as_deref()
    }

    /// The source of requests to work together, if one is set.
    pub fn collaboration_requests(&self) -> Option<&dyn CollaborationRequests> {
        self.collaboration_requests.as_deref()
    }

    /// What makes the project that two accounts agreed on, if one is set.
    pub fn project_founding(&self) -> Option<&dyn ProjectFounding> {
        self.project_founding.as_deref()
    }

    /// What checks a draft of a post, if it is set.
    pub fn post_drafts(&self) -> Option<&dyn PostDrafts> {
        self.post_drafts.as_deref()
    }

    /// What checks a draft of a story, if it is set.
    pub fn story_drafts(&self) -> Option<&dyn StoryDrafts> {
        self.story_drafts.as_deref()
    }

    /// The source of the drafts that two sides look at, if one is set.
    pub fn collaboration_drafts(&self) -> Option<&dyn CollaborationDrafts> {
        self.collaboration_drafts.as_deref()
    }

    /// The source of account standings, if one is set.
    pub fn account_standing(&self) -> Option<&dyn AccountStanding> {
        self.account_standing.as_deref()
    }

    /// The source of who may read an account's content, if one is set.
    pub fn reading_access(&self) -> Option<Arc<dyn ReadingAccess>> {
        self.reading_access.clone()
    }

    /// What suspends accounts, if set.
    pub fn account_suspension(&self) -> Option<&dyn AccountSuspension> {
        self.account_suspension.as_deref()
    }

    /// Who may act for an organisation, if set.
    pub fn acts_for(&self) -> Option<&dyn ActsFor> {
        self.acts_for.as_deref()
    }

    /// What holds the accounts of organisations, if one is set.
    pub fn organisation_accounts(&self) -> Option<&dyn OrganisationAccounts> {
        self.organisation_accounts.as_deref()
    }

    /// The pages that people can follow besides those of people: without
    /// [`VoicesOpen`] not those of organisations.
    pub fn pages(&self) -> Vec<&dyn Pages> {
        let voices = self.extension::<VoicesOpen>().is_some();
        self.all_pages()
            .filter(|pages| voices || pages.kind() != PageKind::Organisation)
            .collect()
    }

    /// The same with those of organisations, also without [`VoicesOpen`]: what
    /// a page has before anything is published there, such as its picture.
    pub fn all_pages(&self) -> impl Iterator<Item = &dyn Pages> {
        self.pages.iter().map(|pages| &**pages)
    }

    /// The sections of the account export, in bundle order.
    pub fn account_exports(&self) -> &[Arc<dyn AccountExport>] {
        &self.account_exports
    }

    /// The signer of the headers of sealed exports, if one is set.
    pub fn export_signer(&self) -> Option<&dyn ExportHeaderSigner> {
        self.export_signer.as_deref()
    }

    /// The signer of publication and comment records, if one is set.
    pub fn record_signer(&self) -> Option<&dyn HubRecordSigner> {
        self.record_signer.as_deref()
    }

    /// The signer of derivation records, if one is set.
    pub fn derivation_signer(&self) -> Option<&dyn DerivationSigner> {
        self.derivation_signer.as_deref()
    }

    /// The tagger of encrypted messages, if one is set.
    pub fn message_tagger(&self) -> Option<&dyn MessageTagger> {
        self.message_tagger.as_deref()
    }

    /// The check of reported messages, if one is set.
    pub fn message_checker(&self) -> Option<&dyn MessageChecker> {
        self.message_checker.as_deref()
    }

    /// The source of who is in a conversation, if one is set.
    pub fn conversations(&self) -> Option<&dyn Conversations> {
        self.conversations.as_deref()
    }

    /// Who wakes devices for private messages, if one is set.
    pub fn message_pushes(&self) -> Option<&dyn MessagePushes> {
        self.message_pushes.as_deref()
    }

    /// The source of the attachments of private messages, if one is set.
    pub fn message_attachments(&self) -> Option<&dyn MessageAttachments> {
        self.message_attachments.as_deref()
    }

    /// The records of media manifests, if they are set.
    pub fn manifest_records(&self) -> Option<&dyn ManifestRecords> {
        self.manifest_records.as_deref()
    }

    /// The source of which manifests published posts name, if one is set.
    pub fn manifest_users(&self) -> Option<&dyn ManifestUsers> {
        self.manifest_users.as_deref()
    }

    /// The source of published posts and their accounts, if one is set.
    pub fn published_posts(&self) -> Option<&dyn PublishedPosts> {
        self.published_posts.as_deref()
    }

    /// The source of published comments, if one is set.
    pub fn published_comments(&self) -> Option<&dyn PublishedComments> {
        self.published_comments.as_deref()
    }

    /// The source of published stories and their accounts, if one is set.
    pub fn published_stories(&self) -> Option<&dyn PublishedStories> {
        self.published_stories.as_deref()
    }

    /// The source of the words of profiles, if one is set.
    pub fn published_profiles(&self) -> Option<&dyn PublishedProfiles> {
        self.published_profiles.as_deref()
    }

    /// The source of the pages of organisations, if one is set.
    pub fn published_organisations(&self) -> Option<&dyn PublishedPages> {
        self.published_organisations.as_deref()
    }

    /// The source of the pages of projects, if one is set.
    pub fn published_projects(&self) -> Option<&dyn PublishedPages> {
        self.published_projects.as_deref()
    }

    /// The pictures of pages, if they are set.
    pub fn page_pictures(&self) -> Option<&dyn PagePictures> {
        self.page_pictures.as_deref()
    }

    /// The source of which content a moderation case needs, if one is set.
    pub fn content_cases(&self) -> Option<&dyn ContentCases> {
        self.content_cases.as_deref()
    }

    /// The hub's delist list, if it is set.
    pub fn media_delisting(&self) -> Option<&dyn MediaDelisting> {
        self.media_delisting.as_deref()
    }

    /// The key directory that signs answers, if one is set.
    pub fn hub_directory(&self) -> Option<&dyn HubDirectory> {
        self.hub_directory.as_deref()
    }

    /// The records of the storage nodes people connected, if they are set.
    pub fn connected_nodes(&self) -> Option<&dyn ConnectedNodes> {
        self.connected_nodes.as_deref()
    }

    /// The reviewer of comments, if one is set.
    pub fn comment_reviewer(&self) -> Option<&dyn CommentReviewer> {
        self.comment_reviewer.as_deref()
    }

    /// The provider that sends wake-ups of `kind`, if one is set.
    pub fn push_provider(&self, kind: PushKind) -> Option<&dyn PushProvider> {
        self.push_providers.get(&kind).map(AsRef::as_ref)
    }

    /// Which device saw what in the last minutes, for the counts of views.
    pub fn recent_views(&self) -> &RecentViews {
        &self.recent_views
    }

    /// The views of posts that this process counted and did not write yet.
    pub fn waiting_post_views(&self) -> &WaitingViews {
        &self.waiting_post_views
    }

    /// The views of stories that this process counted and did not write yet.
    pub fn waiting_story_views(&self) -> &WaitingViews {
        &self.waiting_story_views
    }

    /// The extension of type `T`, if one is set.
    pub fn extension<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.extensions
            .get(&TypeId::of::<T>())
            .and_then(|value| value.downcast_ref::<T>())
    }
}

impl fmt::Debug for AppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppState")
            .field("pool", &self.pool)
            .field("request_verifier", &self.verifier.is_some())
            .field("staff_verifier", &self.staff_verifier.is_some())
            .field("staff_log", &self.staff_log.is_some())
            .field("key_directory", &self.key_directory.is_some())
            .field("key_records", &self.key_records.is_some())
            .field("follow_graph", &self.follow_graph.is_some())
            .field("block_check", &self.block_check.is_some())
            .field("open_invitations", &self.open_invitations.is_some())
            .field("project_places", &self.project_places.is_some())
            .field("project_founding", &self.project_founding.is_some())
            .field("post_drafts", &self.post_drafts.is_some())
            .field("story_drafts", &self.story_drafts.is_some())
            .field("collaboration_drafts", &self.collaboration_drafts.is_some())
            .field(
                "collaboration_requests",
                &self.collaboration_requests.is_some(),
            )
            .field("account_standing", &self.account_standing.is_some())
            .field("reading_access", &self.reading_access.is_some())
            .field("account_suspension", &self.account_suspension.is_some())
            .field("acts_for", &self.acts_for.is_some())
            .field(
                "organisation_accounts",
                &self.organisation_accounts.is_some(),
            )
            .field("account_exports", &self.account_exports.len())
            .field("manifest_records", &self.manifest_records.is_some())
            .field("manifest_users", &self.manifest_users.is_some())
            .field("published_posts", &self.published_posts.is_some())
            .field("published_comments", &self.published_comments.is_some())
            .field("published_stories", &self.published_stories.is_some())
            .field("published_profiles", &self.published_profiles.is_some())
            .field(
                "published_organisations",
                &self.published_organisations.is_some(),
            )
            .field("published_projects", &self.published_projects.is_some())
            .field("page_pictures", &self.page_pictures.is_some())
            .field("content_cases", &self.content_cases.is_some())
            .field("media_delisting", &self.media_delisting.is_some())
            .field("hub_directory", &self.hub_directory.is_some())
            .field("comment_reviewer", &self.comment_reviewer.is_some())
            .field("push_providers", &self.push_providers.keys())
            .field("extensions", &self.extensions.len())
            .finish()
    }
}

/// A backend feature, compiled into the app.
///
/// A module owns the Postgres schema named after it. Its migrations run in
/// that schema, and it must not read or write another module's schema.
/// Modules talk to each other through events, or through an interface in
/// ws-core that the module owning the records implements.
///
/// [`ModuleRegistry::register`] calls each method once, so they should
/// return the same values every time and do no I/O.
pub trait Module: Send + Sync + 'static {
    /// The module's stable name. It is also the name of its Postgres schema
    /// and the prefix of its routes and handler names, so it must never
    /// change. See [`validate_module_name`](crate::validate_module_name) for
    /// the rules.
    fn name(&self) -> &'static str;

    /// The module's migrations in version order. Defaults to none.
    fn migrations(&self) -> Vec<Migration> {
        Vec::new()
    }

    /// The module's HTTP routes and their OpenAPI description. The registry
    /// mounts them under `/{name}`. Defaults to none.
    ///
    /// Add routes with [`OpenApiRouter::routes`] and the
    /// [`utoipa_axum::routes!`] macro over handlers annotated with
    /// `#[utoipa::path]`. That way a route and its documentation come from
    /// the same place and cannot drift apart. [`OpenApiRouter::route`] also
    /// exists, but it adds nothing to the API description, so do not use it
    /// for API endpoints.
    ///
    /// Start from [`OpenApiRouter::default`]: the registry keeps only the
    /// paths and components of the returned description, so its `info`
    /// section is ignored.
    fn routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
    }

    /// Routes whose whole path a protocol fixes, which the registry mounts
    /// as they stand. Defaults to none. Every other route belongs in
    /// [`Module::routes`], where no two modules can claim one path.
    fn fixed_routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
    }

    /// The events the module handles. Defaults to none.
    ///
    /// A module that keeps data about accounts subscribes to
    /// [`AccountDeleted`](crate::AccountDeleted) and removes that data
    /// there (see [`erase_account`](crate::erase_account)).
    fn subscriptions(&self) -> Vec<Subscription> {
        Vec::new()
    }

    /// The module's section of the account export. Defaults to none.
    ///
    /// A module that keeps data about accounts returns one. The account
    /// export combines the records listed in each participating module's
    /// export inventory.
    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        None
    }

    /// The loops the module runs in the worker until shutdown. Defaults to
    /// none.
    fn tasks(&self) -> Vec<Task> {
        Vec::new()
    }
}

/// A subscription together with the module that declared it.
#[derive(Clone)]
pub(crate) struct ModuleSubscription {
    pub(crate) module: &'static str,
    pub(crate) subscription: Subscription,
}

impl ModuleSubscription {
    /// The name stored in the database: `{module}.{handler}`. Prefixing the
    /// module keeps handler names from two modules apart.
    pub(crate) fn qualified_handler(&self) -> String {
        format!("{}.{}", self.module, self.subscription.handler())
    }
}

struct RegisteredModule {
    name: &'static str,
    migrations: Vec<Migration>,
    routes: OpenApiRouter<AppState>,
    fixed_routes: OpenApiRouter<AppState>,
    account_export: Option<Arc<dyn AccountExport>>,
    tasks: Vec<Task>,
}

/// Collects the modules of an app and checks them before anything runs.
#[derive(Default)]
pub struct ModuleRegistry {
    modules: Vec<RegisteredModule>,
    subscriptions: Vec<ModuleSubscription>,
}

impl ModuleRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a module.
    ///
    /// Fails, and leaves the registry unchanged, if the module's name is
    /// invalid or taken, its migration versions do not strictly increase,
    /// or a subscription has an invalid topic or handler name or repeats
    /// a topic and handler pair.
    pub fn register<M: Module>(&mut self, module: M) -> Result<&mut Self, Error> {
        let name = module.name();
        validate_module_name(name)?;
        if self.modules.iter().any(|m| m.name == name) {
            return Err(Error::DuplicateModule(name.to_owned()));
        }

        let migrations = module.migrations();
        migrate::validate_migrations(name, &migrations)?;

        let subscriptions = module.subscriptions();
        let mut seen = HashSet::new();
        for subscription in &subscriptions {
            validate_topic(subscription.topic())?;
            validate_handler_name(subscription.handler())?;
            if !seen.insert((subscription.topic(), subscription.handler())) {
                return Err(Error::DuplicateSubscription {
                    module: name.to_owned(),
                    handler: subscription.handler().to_owned(),
                    topic: subscription.topic().to_owned(),
                });
            }
        }

        self.modules.push(RegisteredModule {
            name,
            migrations,
            routes: module.routes(),
            fixed_routes: module.fixed_routes(),
            account_export: module.account_export(),
            tasks: module.tasks(),
        });
        self.subscriptions
            .extend(
                subscriptions
                    .into_iter()
                    .map(|subscription| ModuleSubscription {
                        module: name,
                        subscription,
                    }),
            );
        Ok(self)
    }

    /// The names of the registered modules, in registration order.
    pub fn module_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.modules.iter().map(|m| m.name)
    }

    /// Each module's migrations, in registration order.
    pub fn migrations(&self) -> impl Iterator<Item = (&'static str, &[Migration])> + '_ {
        self.modules
            .iter()
            .map(|m| (m.name, m.migrations.as_slice()))
    }

    /// Every subscription as `(module, subscription)`, in registration
    /// order. The handler name stored in the database is
    /// `{module}.{handler}`.
    pub fn subscriptions(&self) -> impl Iterator<Item = (&'static str, &Subscription)> + '_ {
        self.subscriptions
            .iter()
            .map(|s| (s.module, &s.subscription))
    }

    /// Every module's section of the account export, in registration
    /// order.
    pub fn account_exports(&self) -> Vec<Arc<dyn AccountExport>> {
        self.modules
            .iter()
            .filter_map(|m| m.account_export.clone())
            .collect()
    }

    /// Every module's tasks as `(module, task)`, in registration order.
    pub fn tasks(&self) -> impl Iterator<Item = (&'static str, &Task)> + '_ {
        self.modules
            .iter()
            .flat_map(|m| m.tasks.iter().map(move |task| (m.name, task)))
    }

    pub(crate) fn module_subscriptions(&self) -> &[ModuleSubscription] {
        &self.subscriptions
    }

    /// All module routes in one router, together with their OpenAPI paths
    /// and components. Each module's routes are nested under `/{name}`,
    /// in the router and in the description alike, so two modules can never
    /// claim the same path. Its [`Module::fixed_routes`] keep their paths.
    pub fn router(&self) -> OpenApiRouter<AppState> {
        self.modules
            .iter()
            .fold(OpenApiRouter::default(), |router, m| {
                router
                    .nest(&format!("/{}", m.name), m.routes.clone())
                    .merge(m.fixed_routes.clone())
            })
    }

    /// Brings the database up to date for this set of modules.
    ///
    /// Runs ws-core's own migrations, then each module's migrations in
    /// registration order (see [`migrate`](crate::migrate)), then records
    /// every subscription. Subscriptions are recorded here rather than when
    /// a dispatcher starts because `publish` reads them: running this before
    /// new code starts serving means no event published by that code misses
    /// a handler it declares.
    ///
    /// Safe to run from several processes at once.
    pub async fn migrate(&self, pool: &PgPool) -> Result<(), Error> {
        migrate::migrate_core(pool).await?;
        for module in &self.modules {
            migrate::migrate(pool, module.name, &module.migrations).await?;
        }
        dispatch::record_subscriptions(pool, &self.subscriptions).await
    }

    /// Fails unless the database is at the version of this set of modules:
    /// ws-core's and every module's migrations all applied, unchanged, and
    /// none applied that the code lacks. It changes nothing in the
    /// database, so a command that must not upgrade the schema under a
    /// running hub can check it instead of calling [`migrate`](Self::migrate).
    /// It does not check the recorded subscriptions.
    ///
    /// # Errors
    ///
    /// [`Error::PendingMigration`] for a database behind the code,
    /// [`Error::MissingMigration`] for one ahead of it,
    /// [`Error::ChecksumMismatch`] for a migration that changed, or the
    /// database error.
    pub async fn check_migrated(&self, pool: &PgPool) -> Result<(), Error> {
        migrate::check_core(pool).await?;
        for module in &self.modules {
            migrate::check_applied(pool, module.name, &module.migrations).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde::{Deserialize, Serialize};
    use tower::ServiceExt;
    use utoipa_axum::routes;

    use super::*;
    use crate::{Delivery, Event};

    #[derive(Serialize, Deserialize)]
    struct Ping;
    impl Event for Ping {
        const TOPIC: &'static str = "test.ping";
        fn accounts(&self) -> Vec<ws_protocol::AccountId> {
            Vec::new()
        }
    }

    struct Fake {
        name: &'static str,
        migrations: Vec<Migration>,
        handlers: Vec<&'static str>,
    }

    impl Fake {
        fn named(name: &'static str) -> Self {
            Self {
                name,
                migrations: Vec::new(),
                handlers: Vec::new(),
            }
        }
    }

    impl Module for Fake {
        fn name(&self) -> &'static str {
            self.name
        }
        fn migrations(&self) -> Vec<Migration> {
            self.migrations.clone()
        }
        fn routes(&self) -> OpenApiRouter<AppState> {
            OpenApiRouter::default().routes(routes!(health))
        }
        fn subscriptions(&self) -> Vec<Subscription> {
            self.handlers
                .iter()
                .map(|&h| {
                    Subscription::new(h, |_state, _delivery: Delivery<Ping>| async { Ok(()) })
                })
                .collect()
        }
    }

    /// Answers with a fixed text.
    #[utoipa::path(get, path = "/health", responses((status = 200, body = String)))]
    async fn health() -> &'static str {
        "ok"
    }

    #[test]
    fn rejects_duplicate_module_names() {
        let mut registry = ModuleRegistry::new();
        assert!(registry.register(Fake::named("posts")).is_ok());
        assert!(matches!(
            registry.register(Fake::named("posts")),
            Err(Error::DuplicateModule(name)) if name == "posts"
        ));
        assert_eq!(registry.module_names().collect::<Vec<_>>(), ["posts"]);
    }

    #[test]
    fn rejects_invalid_and_reserved_module_names() {
        let mut registry = ModuleRegistry::new();
        for name in ["Posts", "ws_core", "", "9lives"] {
            assert!(matches!(
                registry.register(Fake::named(name)),
                Err(Error::InvalidName { .. })
            ));
        }
        assert_eq!(registry.module_names().count(), 0);
    }

    #[test]
    fn rejects_bad_migration_lists() {
        let mut registry = ModuleRegistry::new();
        let mut module = Fake::named("posts");
        module.migrations = vec![Migration::new(2, "b", ""), Migration::new(1, "a", "")];
        assert!(matches!(
            registry.register(module),
            Err(Error::InvalidMigrations { .. })
        ));
    }

    #[test]
    fn rejects_bad_subscriptions_and_leaves_registry_unchanged() {
        let mut registry = ModuleRegistry::new();
        let mut duplicate = Fake::named("feed");
        duplicate.handlers = vec!["on_ping", "on_ping"];
        assert!(matches!(
            registry.register(duplicate),
            Err(Error::DuplicateSubscription { .. })
        ));
        let mut invalid = Fake::named("feed");
        invalid.handlers = vec!["On Ping"];
        assert!(matches!(
            registry.register(invalid),
            Err(Error::InvalidName { .. })
        ));
        assert_eq!(registry.module_names().count(), 0);
        assert_eq!(registry.subscriptions().count(), 0);
    }

    #[test]
    fn same_handler_name_in_two_modules_is_qualified_apart() -> Result<(), Error> {
        let mut registry = ModuleRegistry::new();
        let mut a = Fake::named("a");
        a.handlers = vec!["on_ping"];
        let mut b = Fake::named("b");
        b.handlers = vec!["on_ping"];
        registry.register(a)?.register(b)?;
        let names: Vec<String> = registry
            .module_subscriptions()
            .iter()
            .map(ModuleSubscription::qualified_handler)
            .collect();
        assert_eq!(names, ["a.on_ping", "b.on_ping"]);
        Ok(())
    }

    #[tokio::test]
    async fn extensions_are_found_by_their_type() -> Result<(), sqlx::Error> {
        #[derive(Debug, PartialEq)]
        struct Seed(u8);
        #[derive(Debug, PartialEq)]
        struct Other(u8);
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")?;
        let state = AppState::new(pool);
        assert_eq!(state.extension::<Seed>(), None);
        let state = state.with_extension(Seed(1)).with_extension(Seed(2));
        let copy = state.clone().with_extension(Other(3));
        assert_eq!(state.extension::<Seed>(), Some(&Seed(2)));
        assert_eq!(state.extension::<Other>(), None);
        assert_eq!(copy.extension::<Other>(), Some(&Other(3)));
        assert!(state.key_directory().is_none());
        assert!(state.follow_graph().is_none());
        assert!(state.manifest_records().is_none());
        assert!(state.manifest_users().is_none());
        assert!(state.published_posts().is_none());
        assert!(state.key_records().is_none());
        assert!(state.hub_directory().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn router_nests_each_module_under_its_name() -> Result<(), Box<dyn std::error::Error>> {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Fake::named("a"))?
            .register(Fake::named("b"))?;
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")?;
        let (router, openapi) = registry.router().split_for_parts();
        let app = router.with_state(AppState::new(pool));

        let paths: Vec<&String> = openapi.paths.paths.keys().collect();
        assert_eq!(paths, ["/a/health", "/b/health"]);

        for (path, status) in [
            ("/a/health", StatusCode::OK),
            ("/b/health", StatusCode::OK),
            ("/health", StatusCode::NOT_FOUND),
        ] {
            let request = Request::builder().uri(path).body(Body::empty())?;
            let response = app.clone().oneshot(request).await?;
            assert_eq!(response.status(), status, "{path}");
        }
        Ok(())
    }
}
