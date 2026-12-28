//! Publishing a story, and answering a retry of it.

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    ActingRole, AppState, Caller, ContentCases, ForPartnership, GoesLive, HubDirectory,
    HubRecordSigner, KeyDirectory, ManifestReceipt, ManifestRecords, ManifestUse, ObjectHints,
    PageStanding, PlaceToPublish, Recording, ShowsImage, SignedRequest, Standing, acts_in,
    lock_projects_to_publish, may_act, plays_as_signed,
};
use ws_crypto::VerifyingKey;
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::{
    AspectRatio, DirectoryAnswers, KeyStatus, Publication, Receipts, VideoBlock,
};
use ws_protocol::story::{MentionOpening, SignedStory, StoryContent};
use ws_protocol::terms::PartKind;
use ws_protocol::{AccountId, ContentId, KeyId, Manifest, ObjectRole, UnixTime};

use super::{
    account_deleted, begin, case_from_db, lock_story, manifest_use, media_key_of, mention_changed,
    page_not_found, paid, projects, time_from_db, time_to_db,
};
use crate::VideoStories;
use crate::error::{Code, Failure};

/// The longest video of a story.
const MAX_DURATION_MS: u32 = ws_video::STORY_MAX_DURATION_SECS * 1000;

/// What [`publish`] did.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The hub published the story now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the story before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
    /// Without a signer of records: the hub would publish this draft at this
    /// reading of its clock. It wrote nothing of it.
    Draft(UnixTime),
}

/// The row of an earlier publication: whether the story was deleted, as
/// which one that is withheld by a case its author may know of counts, P, and
/// the record of one that was not.
type Earlier = (bool, i64, Option<Vec<u8>>);

/// What a publication asks the rest of the hub.
#[derive(Clone, Copy)]
pub(crate) struct Hub<'a> {
    pub(crate) keys: &'a dyn KeyDirectory,
    pub(crate) directory: &'a dyn HubDirectory,
    /// None to check a draft, see [`publish`].
    pub(crate) media_key: Option<&'a dyn HubRecordSigner>,
    pub(crate) manifests: &'a dyn ManifestRecords,
    pub(crate) videos: VideoStories,
}

/// What stands beside a story to publish.
#[derive(Clone, Copy, Default)]
pub(crate) struct Beside<'a> {
    /// The project to show it in.
    pub(crate) project: Option<AccountId>,
    /// Whether the author was told that only its members read the story.
    pub(crate) members_only: bool,
    /// The opening of whom it mentions.
    pub(crate) mention: Option<&'a MentionOpening>,
    /// The approved draft of a collaboration that it shows.
    pub(crate) draft: Option<&'a ContentId>,
    /// The request of the partnership that it counts for.
    pub(crate) partnership: Option<&'a [u8; 16]>,
}

/// Publishes a story for the account of the signed request `asked`, or for
/// the organisation it names if [`voice_of`] lets the caller, in `project` if
/// [`lock_project`] lets them, with the opening `mention` of whom it mentions,
/// or returns the record of an earlier publication of the same story id while
/// the story is live. Section 10 of the stories protocol: the checks with the hub clock
/// as now and P, the receipt and publication time, the same reading; then
/// the record, signed with the hub media key, stored with the story in the
/// same transaction.
///
/// For an image or a video story the manifest must already be published
/// through the media module's publish gate.
///
/// A retry does not recheck the manifest: it checks the signer's
/// standing at the stored P, the account and the signature, and answers
/// from the row. A deleted story id is refused with `story_deleted`, a
/// live one answered with its record, an ended one with `expired`. Every
/// refusal commits the transaction so the hub clock reading is stored.
///
/// Without a media key the story is a draft: it passes the same checks, with a
/// manifest that lasts, and the hub publishes nothing.
pub(crate) async fn publish(
    state: &AppState,
    hub: Hub<'_>,
    asked: &SignedRequest,
    signed: &SignedStory,
    beside: Beside<'_>,
) -> Result<Outcome, Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_story(&mut tx, &signed.content_id()).await?;
    hub.directory.check_configuration(&mut tx).await?;
    let outcome = decide(&mut tx, state, hub, asked, signed, beside).await;
    if matches!(outcome, Ok(Outcome::Published(_))) {
        if beside.mention.is_some() {
            mention_changed(&mut tx, &signed.content_id()).await?;
        }
        hold_matched(&mut tx, state, hub, signed).await?;
    }
    // The money of a part, the new row and its event are the last writes, and
    // nothing refuses after them. So a refusal has written the clock reading and
    // nothing else.
    if !matches!(outcome, Err(Failure::Database(_) | Failure::Internal(_))) {
        tx.commit().await?;
    }
    outcome
}

/// Withholds the story `signed`, which `tx` just published, if a list of known
/// pictures knows a picture of it, see [`ws_core::ContentCases::hold`].
async fn hold_matched(
    tx: &mut Transaction<'static, Postgres>,
    state: &AppState,
    hub: Hub<'_>,
    signed: &SignedStory,
) -> Result<(), Failure> {
    let content = signed.unverified_content().map_err(Failure::protocol)?;
    let account = signed.unverified_account().map_err(Failure::protocol)?;
    let Some(manifest) = content.manifest() else {
        return Ok(());
    };
    let matched = hub.manifests.matched_images(tx, &manifest).await?;
    if matched.is_empty() {
        return Ok(());
    }
    let story = ShowsImage::Story(signed.content_id());
    let held = cases(state)?.hold(state, tx, story, &account, &matched);
    Ok(held.await?)
}

fn draft_not_approved() -> Failure {
    Failure::refuse(
        Code::DraftNotApproved,
        "The other side of the collaboration has not approved what this story shows, or the money for its part is not there.",
    )
}

fn cases(state: &AppState) -> Result<&dyn ContentCases, Failure> {
    let cases = state.content_cases();
    cases.ok_or(Failure::Internal("the app has no moderation cases"))
}

/// Whether its author deleted the story, the case that withholds it, when it was
/// published, its record, and whether it ended and that case keeps it.
type EarlierRow = (bool, Option<Vec<u8>>, i64, Option<Vec<u8>>, bool);

/// [`publish`] in the transaction of `conn`, which holds the story id's
/// lock.
async fn decide(
    conn: &mut PgConnection,
    state: &AppState,
    hub: Hub<'_>,
    asked: &SignedRequest,
    signed: &SignedStory,
    Beside {
        project,
        members_only,
        mention,
        draft,
        partnership,
    }: Beside<'_>,
) -> Result<Outcome, Failure> {
    let story_id = signed.content_id();
    // A payload that does not parse names none, and verification below
    // refuses it with its code.
    let claimed = signed.unverified_content().ok();
    let manifest_id = claimed.as_ref().and_then(StoryContent::manifest);
    // An ended story that only a case keeps is refused as one whose row is gone,
    // or a retry would tell its author of a report, and so is one whose removal
    // they may not know of. It ended, so the verification refuses it at any P
    // after now.
    let row: Option<EarlierRow> = sqlx::query_as(concat!(
        "SELECT deleted OR author_deleted, withheld_by, published_at, record, kept
         FROM stories.stories WHERE story_id = $1 AND ",
        author_sees!(),
    ))
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let earlier: Option<Earlier> = match row {
        Some((deleted, Some(case), at, record, kept)) => {
            let told = cases(state)?.told(conn, case_from_db(&case)?).await?;
            (told || !kept).then_some((deleted || told, at, record))
        }
        Some((deleted, None, at, record, _)) => Some((deleted, at, record)),
        None => None,
    };
    if earlier.is_none()
        && hub.videos == VideoStories::Off
        && matches!(claimed, Some(StoryContent::Video { .. }))
    {
        return Err(Failure::refuse(
            Code::UnsupportedBlock,
            "This hub takes no video stories.",
        ));
    }

    let receipt = match (&earlier, manifest_id) {
        (None, Some(id)) => hub.manifests.lock_manifest(conn, &id).await?,
        _ => None,
    }
    .filter(|receipt| !receipt.is_deleted());
    // The manifest of a story that moderators alone see is a deleted one to a
    // new story, so that its photo comes back only through a registration of
    // its own, which scans it.
    let receipt = match (receipt, manifest_id) {
        (Some(receipt), Some(id)) => {
            let now = hub.keys.peek_hub_clock(conn).await?;
            let needed = manifest_use(conn, &id, now).await?;
            let hidden = [ManifestUse::Withheld, ManifestUse::Kept].contains(&needed);
            (!hidden).then_some(receipt)
        }
        _ => None,
    };
    let caller = asked.caller();
    // Before every other account and page, as the order of the locks says. Only
    // step 5 below uses the answer, once the story verified.
    let may_name = match (&earlier, mention, signed.unverified_account()) {
        (None, Some(opening), Ok(author)) => {
            lock_mentioned(conn, state, &caller.account(), &author, &opening.account()).await?
        }
        _ => false,
    };
    let voice = voice_of(conn, state, asked, signed, earlier.is_none()).await?;
    let account = voice.unwrap_or(caller.account());
    let for_members = match (&earlier, project) {
        (None, Some(project)) => {
            let project = (project, members_only);
            lock_project(conn, state, &caller.account(), voice, project, draft).await?
        }
        (None, None) => {
            lock_projects_to_publish(state, conn, &account, None, None, None, draft).await?;
            false
        }
        (Some(_), _) => false,
    };
    // One that does not parse is refused by the verification below, with its code.
    let drafts = state
        .collaboration_drafts()
        .filter(|_| hub.media_key.is_some() && earlier.is_none() && claimed.is_some());
    if let Some(drafts) = drafts {
        let mentioned = mention.map(MentionOpening::account);
        let may_run = drafts.lock_story(conn, signed, mentioned.as_ref(), draft);
        if !may_run.await? {
            return Err(draft_not_approved());
        }
    }
    let signer = signed.signer_key_id();
    let asking = voice.map(|_| caller);
    let keys = lock_signers(conn, hub, &account, signer, receipt.as_ref(), asking).await?;
    let now = hub.keys.hub_clock(conn).await?;
    let published_at = match &earlier {
        Some((_, stored_at, _)) => time_from_db(*stored_at)?,
        None => now,
    };

    // Step 1: the story and its manifest.
    let received = receipt.as_ref().map_or(published_at, |r| r.received_at);
    let mut answers = DirectoryAnswers::from_hub_records();
    for (key, key_account, status) in &keys {
        answers = answers.with_device_key(key, *key_account, *status);
    }
    let receipts = Receipts::new(published_at, manifest_id.map(|id| (id, received)));
    let listed = receipt.as_ref().and_then(|r| r.envelope.as_deref());
    let verified = if hub.media_key.is_some() {
        signed.verify_for_publication(&answers, account, receipts, published_at, listed, now)
    } else {
        signed.verify_draft(&answers, account, receipts, listed, now)
    };
    if let Some((deleted, _, record)) = earlier {
        // Verification without the manifest of a story with media ends with
        // this error, after every check of the story itself.
        if let Err(error) = verified
            && error != ws_protocol::Error::ManifestMismatch
        {
            return Err(Failure::protocol(error));
        }
        if deleted {
            return Err(Failure::refuse(
                Code::StoryDeleted,
                "This story was deleted, and its id is never published again.",
            ));
        }
        return existing(hub.directory, record, published_at, now).map(Outcome::Existing);
    }
    let (story, manifest) = verified.map_err(Failure::protocol)?;
    // Step 2: the manifest's freshness at P.
    if let Some(manifest) = &manifest {
        manifest
            .contents()
            .check_publishable(published_at)
            .map_err(|_| {
                Failure::refuse(Code::Expired, "The manifest is too old for this story.")
            })?;
    }
    // Step 3: the story's publish rule.
    story
        .contents()
        .check_publishable()
        .map_err(Failure::publish)?;
    // Step 4: the files.
    if let Some(manifest) = &manifest {
        let id = manifest.id();
        let hints = hub.manifests.image_hints(conn, &[id]).await?;
        let shown = match story.contents().content() {
            StoryContent::Text(_) => Vec::new(),
            StoryContent::Image { image, .. } => check_image(image.original(), &hints)?,
            StoryContent::Video { video, .. } => {
                // The media module says so for a manifest that expires.
                if hub.media_key.is_none() && video.duration_ms().get() > MAX_DURATION_MS {
                    let detail = "A story plays for 60 seconds at most.";
                    return Err(Failure::refuse(Code::VideoTooLong, detail));
                }
                let scans = hub.manifests.recordings(conn, &id).await?;
                check_video(video, &scans, &hints)?
            }
        };
        check_unused(manifest.contents(), &shown)?;
    }

    // Step 5: the mention.
    match mention {
        Some(opening) if story.contents().mentioned(&opening.to_bytes()).is_some() => {
            let mentioned = opening.account();
            let reads = match project.filter(|_| for_members) {
                // One of the project's list of members, which its members read.
                // Who acts there for an organisation is not theirs to know.
                Some(project) => {
                    let (pages, _) = projects(state)?;
                    pages.has_member(conn, &project, &mentioned).await?
                }
                None => true,
            };
            if !may_name || !reads {
                return Err(Failure::refuse(
                    Code::MentionRefused,
                    "The story cannot mention this account.",
                ));
            }
        }
        None if !story.contents().has_mention() => {}
        _ => {
            return Err(Failure::refuse(
                Code::Malformed,
                "The mention does not open what the story was signed with.",
            ));
        }
    }

    if partnership.is_some() && !story.contents().paid_partnership() {
        return Err(Failure::refuse(
            Code::MissingPartnershipLabel,
            "A story for a partnership carries the paid-partnership label.",
        ));
    }

    let Some(media_key) = hub.media_key else {
        return Ok(Outcome::Draft(now));
    };
    let named = manifest_id.map(|id| (id, received));
    let record = sign(media_key, story_id, account, named, now)?;
    let at = time_to_db(now)?;
    // After everything that can refuse, and before the row of the story, since
    // a refusal commits.
    let live = match drafts.zip(draft) {
        Some((drafts, draft)) => {
            let matched = match &manifest_id {
                Some(id) => hub.manifests.matched_images(conn, id).await?,
                None => Vec::new(),
            };
            let (story, is_withheld) = (Some(&story_id), !matched.is_empty());
            let live = drafts.draft_goes_live(state, conn, draft, story, now, is_withheld);
            live.await?
        }
        None => GoesLive::Live { paid_by: None },
    };
    let GoesLive::Live { mut paid_by } = live else {
        return Err(draft_not_approved());
    };
    // A paid part may have taken the project public.
    let for_members = match (project, draft) {
        (Some(project), Some(_)) if for_members => is_private(conn, state, project).await?,
        _ => for_members,
    };
    if let Some(request) = partnership {
        let drafts = drafts.ok_or(Failure::Internal("the app has no collaborations"))?;
        let counts = ForPartnership {
            request,
            author: &account,
            content: &story_id,
            kind: PartKind::Story,
            at: now,
        };
        paid_by = drafts.counts_for_partnership(state, conn, counts).await?;
        if paid_by.is_none() {
            return Err(Failure::refuse(
                Code::PartnershipNotRunning,
                "No paid month of this partnership runs, or the account does not deliver in it.",
            ));
        }
    }
    sqlx::query(
        "INSERT INTO stories.stories
             (story_id, account, published_at, envelope, signer_key_id, record, manifest_id,
              published_by, project, for_members, mention)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(&story_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(at)
    .bind(signed.as_bytes())
    .bind(&signer.as_bytes()[..])
    .bind(&record)
    .bind(manifest_id.map(|id| id.to_bytes().to_vec()))
    .bind(asking.map(|member| member.account().as_bytes().to_vec()))
    .bind(project.map(|project| project.as_bytes().to_vec()))
    .bind(for_members)
    .bind(mention.map(|opening| opening.to_bytes().to_vec()))
    .execute(&mut *conn)
    .await?;
    sqlx::query("INSERT INTO stories.views (story_id) VALUES ($1)")
        .bind(&story_id.to_bytes()[..])
        .execute(&mut *conn)
        .await?;
    if let Some(payer) = paid_by {
        paid::note(state, conn, &story_id, &payer).await?;
    }
    Ok(Outcome::Published(record))
}

/// Whether a story of `author`, for which `person` asks, may mention
/// `mentioned`: another person with an open account, whom no block stands
/// between and either of the two. That holds until the transaction ends for the
/// account and for a block with the author, so that what follows a deletion or a
/// block finds the story.
async fn lock_mentioned(
    conn: &mut PgConnection,
    state: &AppState,
    person: &AccountId,
    author: &AccountId,
    mentioned: &AccountId,
) -> Result<bool, Failure> {
    let standing = state.account_standing();
    let standing = standing.ok_or(Failure::Internal("the app has no account standing"))?;
    let blocks = state.block_check();
    let blocks = blocks.ok_or(Failure::Internal("the app has no block check"))?;
    let accounts = [*mentioned, *author, *person];
    let found = standing.lock_standing(conn, &accounts).await?;
    let gone = |standing: &Standing| matches!(standing, Standing::Deleted | Standing::Unknown);
    if mentioned == author || found.first() != Some(&Standing::Active) || found.iter().any(gone) {
        return Ok(false);
    }
    let with_author = blocks.lock_blocked_between(conn, author, mentioned).await?;
    Ok(with_author == [false; 2]
        && !blocks.blocked_between(conn, person, mentioned).await?
        && standing.hidden(conn, &[*mentioned]).await?.is_empty())
}

/// The organisation in whose voice `story` speaks, or `None` for a story that
/// names the caller of `asked`. Refuses every other account with
/// `wrong_account`, so that a stranger learns nothing.
///
/// The role holds until the transaction ends. The organisation pays for the
/// request from its own budget. A `new` story needs a page that is public when
/// this asks: it may stop being so before the commit.
async fn voice_of(
    conn: &mut PgConnection,
    state: &AppState,
    asked: &SignedRequest,
    story: &SignedStory,
    new: bool,
) -> Result<Option<AccountId>, Failure> {
    let caller = asked.caller().account();
    let named = story.unverified_account().ok();
    let Some(organisation) = named.filter(|named| *named != caller) else {
        return Ok(None);
    };
    if state.acts_for().is_none()
        || !may_act(state, conn, &caller, &organisation, ActingRole::Editor, &[]).await?
    {
        return Err(Failure::refuse(
            Code::WrongAccount,
            "The caller publishes for no account but their own and their organisations'.",
        ));
    }
    asked
        .admit_organisation(organisation)
        .map_err(Failure::RateLimited)?;
    let mut public = !new;
    for pages in state.open_pages() {
        public = public || pages.lock_public(conn, &organisation).await?;
    }
    if !public {
        return Err(Failure::refuse(
            Code::PageNotPublic,
            "An organisation publishes while its page is public.",
        ));
    }
    Ok(Some(organisation))
}

/// Locks `project`, so that a story of `person`, or of the organisation `voice`
/// that they act for there ([`acts_in`]), may stand in it until the transaction
/// ends. `members_only` is what [`Beside::members_only`] says. Returns whether only its members read the project now.
///
/// # Errors
///
/// `page_not_found` for a project that whoever the story names is not in, or
/// that is archived. `project_opens_later` for a paid part whose project has to
/// stay private for some days yet, and `page_not_public` for one in another
/// project that not everybody reads. `project_public` for a public one with
/// `members_only`.
async fn lock_project(
    conn: &mut PgConnection,
    state: &AppState,
    person: &AccountId,
    voice: Option<AccountId>,
    (project, members_only): (AccountId, bool),
    draft: Option<&ContentId>,
) -> Result<bool, Failure> {
    projects(state)?;
    let missing = Failure::Internal("the app has no account standing");
    let standing = state.account_standing().ok_or(missing)?;
    let of_person = standing.lock_standing(conn, &[*person]).await?;
    if of_person.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let author = voice.unwrap_or(*person);
    if !acts_in(state, conn, person, &author, project.as_bytes()).await? {
        return Err(page_not_found());
    }
    let to = Some(&project);
    let private = to.filter(|_| members_only);
    match lock_projects_to_publish(state, conn, &author, to, private, None, draft).await? {
        PlaceToPublish::Open => {}
        PlaceToPublish::Public => {
            return Err(Failure::refuse(
                Code::ProjectPublic,
                "The project is public now, and the author was told that only its members read \
                 the story.",
            ));
        }
        PlaceToPublish::Closed => return Err(page_not_found()),
        PlaceToPublish::OpensAt(at) => return Err(Failure::opens_later(at)),
        PlaceToPublish::Hidden => {
            return Err(Failure::refuse(
                Code::PageNotPublic,
                "A paid part shows in no other project than its own that only members read.",
            ));
        }
    }
    // Again under the project's lock, for whom the organisation named.
    if !acts_in(state, conn, person, &author, project.as_bytes()).await? {
        return Err(page_not_found());
    }
    is_private(conn, state, project).await
}

/// Whether only its members read `project` now. The caller holds its lock.
async fn is_private(
    conn: &mut PgConnection,
    state: &AppState,
    project: AccountId,
) -> Result<bool, Failure> {
    let (pages, _) = projects(state)?;
    let known = pages.known(conn, &[project]).await?;
    Ok(known
        .iter()
        .any(|(_, standing)| *standing == PageStanding::Unverified))
}

/// Locks for `account`, whose story it is, the story's signing key `signer`
/// and the one that signed the manifest of `receipt`, and for an
/// organisation the key of the member `asking`, whose suspension waits for
/// it or refuses this publication, all shared, in ascending key id order, as
/// an account deletion takes them. Returns the keys that can count, each
/// with its account and standing: a key the hub has no record of, or that a
/// hub key certificate names, is left out.
async fn lock_signers(
    conn: &mut PgConnection,
    hub: Hub<'_>,
    account: &AccountId,
    signer: KeyId,
    receipt: Option<&ManifestReceipt>,
    asking: Option<Caller>,
) -> Result<Vec<(VerifyingKey, AccountId, KeyStatus)>, Failure> {
    let mut ids = vec![signer];
    ids.extend(receipt.map(|r| r.signer));
    ids.extend(asking.map(|member| member.key_id()));
    ids.sort_unstable();
    ids.dedup();
    let hub_keys = hub.directory.certified_hub_keys(&ids);
    let mut keys = Vec::with_capacity(ids.len());
    for id in &ids {
        let member = asking.filter(|member| member.key_id() == *id);
        let person = member.map_or(*account, |member| member.account());
        let Some(record) = hub.keys.lock_publishing_key(conn, &person, id).await? else {
            continue;
        };
        if hub_keys.contains(id) {
            continue;
        }
        let key = VerifyingKey::from_bytes(&record.key)
            .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
        let status = record
            .revoked_at
            .map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        keys.push((key, record.account, status));
    }
    Ok(keys)
}

/// The pixel size of the image `original`. A delisted one has no hints and is
/// refused with `media_not_scanned`.
fn size_of(original: ContentId, hints: &[ObjectHints]) -> Result<(u32, u32), Failure> {
    let found = hints.iter().find(|found| found.content_id == original);
    found
        .map(|found| (found.hints.width, found.hints.height))
        .ok_or(Failure::refuse(
            Code::MediaNotScanned,
            "The hub holds no pixel size for this image. Register its manifest again; \
             if the hub still holds none, upload the image again in a new manifest.",
        ))
}

/// Section 10, step 4, for an image: its pixel size matches 9:16. Answers the
/// originals the story shows.
fn check_image(original: ContentId, hints: &[ObjectHints]) -> Result<Vec<ContentId>, Failure> {
    let (width, height) = size_of(original, hints)?;
    if !AspectRatio::Portrait9x16.matches(width, height) {
        return Err(Failure::refuse(
            Code::AspectMismatch,
            "The image's pixel size does not match 9:16.",
        ));
    }
    Ok(vec![original])
}

/// Section 10, step 4, for a video: it has a poster of its shape, and it is
/// what the scan found. That its size is 9:16 the format says, and that it is
/// short enough the media module, before it takes the manifest. Answers the originals the story shows.
fn check_video(
    video: &VideoBlock,
    scans: &[(ContentId, Recording)],
    hints: &[ObjectHints],
) -> Result<Vec<ContentId>, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let Some(poster) = video.poster() else {
        return refuse(
            Code::PosterMissing,
            "A video needs a poster: the hub cannot make one.",
        );
    };
    let found = scans.iter().find(|(file, _)| *file == video.original());
    let (duration_ms, size) = match found.map(|(_, recording)| *recording) {
        Some(Recording::Playable { duration_ms, size }) => (duration_ms, size),
        Some(Recording::Refused) => {
            return refuse(
                Code::MediaRefused,
                "The hub does not take this file, whatever shows it.",
            );
        }
        Some(Recording::Pending) | None => {
            return refuse(
                Code::MediaNotScanned,
                "The hub has not finished with this file. Register its manifest again until \
                 the hub accepts it, then send the story again.",
            );
        }
    };
    if !plays_as_signed(duration_ms, video.duration_ms()) {
        return refuse(
            Code::DurationMismatch,
            "The file does not play for as long as the block states.",
        );
    }
    let [width, height] = video.size().map(|side| u32::from(side.get()));
    if size != Some((width, height)) {
        return refuse(
            Code::AspectMismatch,
            "The video is not shown at the size the block states.",
        );
    }
    let (width, height) = size_of(poster, hints)?;
    if !video.fits_poster(width, height) {
        return refuse(
            Code::AspectMismatch,
            "The poster does not have the shape of the video.",
        );
    }
    Ok(vec![video.original(), poster])
}

/// Section 10, step 4: the manifest lists no original but those of `shown`.
fn check_unused(manifest: &Manifest, shown: &[ContentId]) -> Result<(), Failure> {
    if manifest
        .objects()
        .iter()
        .any(|entry| entry.role() == ObjectRole::Original && !shown.contains(&entry.id()))
    {
        return Err(Failure::refuse(
            Code::UnusedMedia,
            "The manifest lists an original the story does not show.",
        ));
    }
    Ok(())
}

/// The stored record of a story published at `published_at`, for a retry
/// at `now`: refused with `expired` once the story has ended, and with
/// `hub_key_unusable` while a verifier cannot use the media key that
/// signed it.
fn existing(
    hub: &dyn HubDirectory,
    record: Option<Vec<u8>>,
    published_at: UnixTime,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    let record = record.ok_or(Failure::Internal("a published story without a record"))?;
    if now.as_secs() >= published_at.as_secs().saturating_add(STORY_LIFETIME_SECS) {
        return Err(Failure::refuse(Code::Expired, "This story has ended."));
    }
    hub.check_hub_keys(&[media_key_of(&record)?], now)?;
    Ok(record)
}

/// The publication record of the story `story_id` of `account`, received
/// and published at `now`, signed with `media_key`, which must be able to
/// sign at `now`. For a story with media, the record names the manifest and
/// its receipt time.
fn sign(
    media_key: &dyn HubRecordSigner,
    story_id: ContentId,
    account: AccountId,
    manifest: Option<(ContentId, UnixTime)>,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    media_key
        .check_signing(now)
        .map_err(Failure::HubKeyUnusable)?;
    Publication::new(story_id, account, Receipts::new(now, manifest), now)
        .and_then(|record| media_key.sign_publication(&record))
        .map(|signed| signed.as_bytes().to_vec())
        .map_err(|_| Failure::Internal("signing a publication record failed"))
}
