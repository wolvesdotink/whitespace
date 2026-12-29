//! Whether what a notification says of a comment, a follow, an invitation, a
//! place in a project or a request to work together still stands, and what more
//! there is to say of it, from the modules that own them.

use std::collections::{HashMap, HashSet};

use sqlx::PgConnection;
use ws_core::{
    ActingRole, AppState, DecidedComment, PageStanding, ProjectPlace, RequestPlace, ShareOffers,
    StoryMention, read_as_member, without_blocked,
};
use ws_protocol::{AccountId, ContentId};

use crate::error::Failure;
use crate::store::{self, Stored, Subject};

const UNWIRED: Failure = Failure::Internal("the app lacks a source of what others did");

/// What the modules that own them say now of what the notifications name.
#[derive(Debug, Default)]
pub(crate) struct Known {
    /// What became of comments of the account.
    pub(crate) comments: Vec<DecidedComment>,
    /// Since when a project of the account is public, or will be.
    pub(crate) public_at: Vec<([u8; 16], i64)>,
    /// Before when no paid part takes a project of the account public.
    pub(crate) part_from: Vec<([u8; 16], i64)>,
    /// The role that the account has where one changed.
    pub(crate) roles: Vec<(Subject, &'static str)>,
    /// The stories that mention the account.
    pub(crate) mentions: Vec<StoryMention>,
    /// The requests whose thread waits for the word of the account, each with
    /// the organisation that added it.
    pub(crate) offered: Vec<([u8; 16], AccountId)>,
}

/// The page of the list of `account` above `newer_than` and below
/// `older_than` as `asks` reads it, without what [`ended`], and what is
/// [`Known`] of it.
pub(crate) async fn list(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
    asks: (&AccountId, bool),
    newer_than: i64,
    older_than: Option<i64>,
) -> Result<(Vec<Stored>, Known), Failure> {
    let done = store::activity(conn, account, newer_than, older_than).await?;
    let (ended, known) = ended(state, conn, account, asks, &done).await?;
    let page = store::page(conn, account, newer_than, older_than, &ended).await?;
    Ok((page, known))
}

/// The `seq` of each of `rows`, the activity of `account`, that its list
/// leaves out now, and what is [`Known`] of the others. It leaves out a comment of `account` that is gone, a post without a
/// published comment of another account, a post in a collection that is deleted or
/// removed, a follow that ended, an invitation
/// that is no longer open, a project that `account` no longer owns, a role that
/// `account` no longer has because it left, a project that it left or owns now, what
/// concerns the money of an organisation that it no longer owns, a project
/// that does not go public any more or that `account` left, a share of a
/// project's money that does not wait for the yes of `account` any more, a key of an
/// organisation of which `account` is no owner or admin any more, a request
/// that no longer waits for the answer of `account`, or that is gone after it
/// was accepted, a thread that does not wait for the word of `account` any
/// more, a story that does not show or not mention `account` any more
/// or whose page is not public, comments and a follow of accounts that are
/// deleted or closed, and a follow, a mention and an invitation of an account that a block separates from `account`. No block
/// is asked about for a comment: the comments module hides it when `account`
/// blocks its writer, and it stays public under the writer's own block,
/// which leaving it out would tell. The collaborations module says which
/// requests a block hides, for the same reason. Without `all` it leaves out
/// every project and every request: those of an organisation are for whoever
/// acts for it there. A share that waits for an organisation is for its owners
/// alone. Of a post or a story in a private project it tells only if
/// `person`, who asks, is in it.
async fn ended(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
    (person, all): (&AccountId, bool),
    rows: &[Stored],
) -> Result<(Vec<i64>, Known), Failure> {
    let (mut posts, mut followers, mut inviting) = (Vec::new(), Vec::new(), Vec::new());
    let (mut projects, mut own, mut owned) = (Vec::new(), Vec::new(), Vec::new());
    let (mut requests, mut naming, mut threads) = (Vec::new(), Vec::new(), Vec::new());
    let (mut collected, mut shares, mut parts) = (Vec::new(), Vec::new(), Vec::new());
    let mut member_of = Vec::new();
    // What stands, each with an account behind it.
    let mut stands: Vec<(Subject, Option<AccountId>)> = Vec::new();
    for row in rows {
        match row.subject {
            Subject::PostCommented(id) => posts.extend(ContentId::from_bytes(&id).ok()),
            Subject::PostCollected(id) => collected.extend(ContentId::from_bytes(&id).ok()),
            Subject::CommentDecided(id) => own.extend(ContentId::from_bytes(&id).ok()),
            Subject::StoryMentioned(id) => naming.extend(ContentId::from_bytes(&id).ok()),
            Subject::Followed(id) => followers.push(AccountId::from_bytes(id)),
            Subject::OrganisationInvited(id) => inviting.push(id),
            Subject::ProjectInvited(id)
            | Subject::ProjectOwned(id)
            | Subject::ProjectNamed(id)
            | Subject::ProjectAnnounced(id)
            | Subject::ProjectPartExpected(id)
            | Subject::ProjectRoleChanged(id)
            | Subject::ProjectPassedOn(id)
            | Subject::ProjectArchived(id) => projects.push(id),
            Subject::OrganisationRoleChanged(id) => member_of.push(id),
            Subject::ShareOffered(id) => shares.push(id),
            Subject::OrganisationPayoutFailed(_)
            | Subject::OrganisationLoginOpen(_)
            | Subject::OrganisationPayoutBankChanged(_) => {
                owned.push(row.subject);
            }
            Subject::CollaborationRequested(id)
            | Subject::CollaborationAccepted(id)
            | Subject::TermsWritten(id)
            | Subject::TermsSigned(id)
            | Subject::DraftSubmitted(id)
            | Subject::DraftApproved(id)
            | Subject::DraftChangesAsked(id)
            | Subject::DraftAnswerDue(id)
            | Subject::PartPaid(id)
            | Subject::PartReturned(id)
            | Subject::PartObjected(id)
            | Subject::ObjectionDecided(id)
            | Subject::MonthOver(id)
            | Subject::MonthNotCharged(id)
            | Subject::PartnershipEnded(id)
            | Subject::PartGone(id) => requests.push(id),
            Subject::PartLive(part) => {
                requests.extend(part.first_chunk());
                parts.push(part);
            }
            Subject::ThreadOffered(id) => threads.push(id),
            // What a person got stays theirs to read of, also when it went back.
            Subject::SupportReceived(_) => stands.push((row.subject, None)),
            // It stands, but shows an organisation's editor that the project exists.
            Subject::PostOffProject(_) | Subject::StoryOffProject(_) if all => {
                stands.push((row.subject, None));
            }
            Subject::KeyShared(id) => {
                let roles = state.acts_for().ok_or(UNWIRED)?;
                let organisation = AccountId::from_bytes(id);
                let role = roles.holds_role(conn, account, &organisation, ActingRole::Admin);
                if role.await? {
                    stands.push((row.subject, None));
                }
            }
            // A decision always stands.
            _ => {}
        }
    }
    if !posts.is_empty() {
        let served = state.published_posts().ok_or(UNWIRED)?;
        let served = served.post_accounts(conn, &posts, Some(person)).await?;
        let served: Vec<ContentId> = served.into_iter().map(|(post, _)| post).collect();
        let comments = state.published_comments().ok_or(UNWIRED)?;
        let mut writers = comments.recent_writers(conn, account, &served).await?;
        let projects: Vec<AccountId> = writers.iter().filter_map(|by| by.project).collect();
        let read = read_as_member(&state.pages(), conn, Some(person), &projects).await?;
        writers.retain(|by| by.project.is_none_or(|project| read.contains(&project)));
        stands.extend(writers.into_iter().map(|comment| {
            let post = Subject::PostCommented(comment.post_id.to_bytes());
            (post, Some(comment.writer))
        }));
    }
    if !collected.is_empty() {
        let served = state.published_posts().ok_or(UNWIRED)?;
        let served = served.post_accounts(conn, &collected, Some(person)).await?;
        stands.extend(
            served
                .into_iter()
                .map(|(post, _)| (Subject::PostCollected(post.to_bytes()), None)),
        );
    }
    let mut known = Known::default();
    for id in member_of {
        let roles = state.acts_for().ok_or(UNWIRED)?;
        let organisation = AccountId::from_bytes(id);
        let from_the_top = [
            (ActingRole::Owner, "owner"),
            (ActingRole::Admin, "admin"),
            (ActingRole::Editor, "editor"),
            (ActingRole::Member, "member"),
        ];
        for (role, name) in from_the_top {
            if (roles.holds_role(conn, account, &organisation, role)).await? {
                let subject = Subject::OrganisationRoleChanged(id);
                known.roles.push((subject, name));
                stands.push((subject, None));
                break;
            }
        }
    }
    if !own.is_empty() {
        let comments = state.published_comments().ok_or(UNWIRED)?;
        known.comments = comments.decided_comments(conn, account, &own).await?;
        let ids = known
            .comments
            .iter()
            .map(|comment| comment.comment_id.to_bytes());
        stands.extend(ids.map(|id| (Subject::CommentDecided(id), None)));
    }
    if !naming.is_empty() {
        let stories = state.published_stories().ok_or(UNWIRED)?;
        let mut found = stories.mentions_of(conn, account, &naming).await?;
        let projects: Vec<AccountId> = found.iter().filter_map(|story| story.project).collect();
        let read = read_as_member(&state.pages(), conn, Some(person), &projects).await?;
        let authors = found.iter().map(|story| story.author);
        let ids: Vec<AccountId> = projects.iter().copied().chain(authors).collect();
        let mut standings = HashMap::new();
        for pages in state.pages() {
            standings.extend(pages.known(conn, &ids).await?);
        }
        let shown = |page: AccountId| standings.get(&page) == Some(&PageStanding::Shown);
        found.retain(|story| {
            let reads = |project| read.contains(&project) || !story.for_members && shown(project);
            let by_page = standings.contains_key(&story.author);
            (!by_page || shown(story.author)) && story.project.is_none_or(reads)
        });
        stands.extend(found.iter().map(|story| {
            let subject = Subject::StoryMentioned(story.story_id.to_bytes());
            (subject, Some(story.author))
        }));
        known.mentions = found;
    }
    if !followers.is_empty() {
        let graph = state.follow_graph().ok_or(UNWIRED)?;
        let followers = graph.followers_among(conn, account, &followers).await?;
        stands.extend(
            followers
                .into_iter()
                .map(|by| (Subject::Followed(*by.as_bytes()), Some(by))),
        );
    }
    let others: Vec<AccountId> = stands.iter().filter_map(|(_, by)| *by).collect();
    if !others.is_empty() {
        let standing = state.account_standing().ok_or(UNWIRED)?;
        let hidden = standing.hidden(conn, &others).await?;
        stands.retain(|(_, by)| by.is_none_or(|by| !hidden.contains(&by)));
    }
    if !inviting.is_empty() {
        let open = state.open_invitations().ok_or(UNWIRED)?;
        let open = open.open_invitations(conn, account, &inviting).await?;
        stands.extend(
            open.into_iter()
                .map(|(id, by)| (Subject::OrganisationInvited(id), by)),
        );
    }
    if !owned.is_empty() {
        let pages = state.published_organisations().ok_or(UNWIRED)?;
        let now = pages.owned(conn, account).await?;
        owned.retain(|subject| now.iter().any(|id| subject.id() == id));
        stands.extend(owned.into_iter().map(|subject| (subject, None)));
    }
    if let (false, Some(ShareOffers(offers))) = (shares.is_empty(), state.extension()) {
        let pages = state.published_organisations().ok_or(UNWIRED)?;
        // Of the list of an organisation, whose money is its owners' alone.
        let reads = person == account || {
            let owned = pages.owned(conn, person).await?;
            owned.contains(account.as_bytes())
        };
        if reads {
            let waiting = offers.offered_shares(conn, account, &shares).await?;
            stands.extend(
                waiting
                    .into_iter()
                    .map(|id| (Subject::ShareOffered(id), None)),
            );
        }
    }
    if all && !projects.is_empty() {
        let places = state.project_places().ok_or(UNWIRED)?;
        let mut places = places.project_places(conn, account, &projects).await?;
        // The worker takes the names of whoever left an organisation later.
        let named = places.iter().filter_map(|(_, place)| match place {
            ProjectPlace::Named(organisation) => Some(*organisation),
            _ => None,
        });
        let mut left = Vec::new();
        for organisation in named.collect::<HashSet<_>>() {
            let roles = state.acts_for().ok_or(UNWIRED)?;
            let member = roles.holds_role(conn, account, &organisation, ActingRole::Member);
            if !member.await? {
                left.push(ProjectPlace::Named(organisation));
            }
        }
        places.retain(|(_, place)| !left.contains(place));
        for (id, place) in &places {
            let role = match place {
                ProjectPlace::Admin => "admin",
                ProjectPlace::Contributor => "contributor",
                // Whoever owns it reads that instead.
                _ => continue,
            };
            known.roles.push((Subject::ProjectRoleChanged(*id), role));
            stands.push((Subject::ProjectPassedOn(*id), None));
        }
        stands.extend(places.into_iter().map(|(id, place)| match place {
            ProjectPlace::Owner => (Subject::ProjectOwned(id), None),
            ProjectPlace::Admin | ProjectPlace::Contributor => {
                (Subject::ProjectRoleChanged(id), None)
            }
            ProjectPlace::Archived => (Subject::ProjectArchived(id), None),
            ProjectPlace::Invited(by) => (Subject::ProjectInvited(id), by),
            ProjectPlace::Named(_) => (Subject::ProjectNamed(id), None),
            ProjectPlace::Announced(at) => {
                known.public_at.push((id, at));
                (Subject::ProjectAnnounced(id), None)
            }
            ProjectPlace::PartExpected(at) => {
                known.part_from.push((id, at));
                (Subject::ProjectPartExpected(id), None)
            }
        }));
    }
    if all && !requests.is_empty() {
        let places = state.collaboration_requests().ok_or(UNWIRED)?;
        let standing = state.account_standing().ok_or(UNWIRED)?;
        let blocks = state.block_check().ok_or(UNWIRED)?;
        let places = places.request_places(conn, standing, blocks, account, &requests);
        for (id, place) in places.await? {
            match place {
                RequestPlace::Asked => stands.push((Subject::CollaborationRequested(id), None)),
                RequestPlace::Side => {
                    let of_it = parts.iter().filter(|part| part.starts_with(&id));
                    stands.extend(of_it.map(|part| (Subject::PartLive(*part), None)));
                    stands.extend([
                        (Subject::CollaborationAccepted(id), None),
                        (Subject::TermsWritten(id), None),
                        (Subject::TermsSigned(id), None),
                        (Subject::DraftSubmitted(id), None),
                        (Subject::DraftApproved(id), None),
                        (Subject::DraftChangesAsked(id), None),
                        (Subject::DraftAnswerDue(id), None),
                        (Subject::PartPaid(id), None),
                        (Subject::PartReturned(id), None),
                        (Subject::PartObjected(id), None),
                        (Subject::ObjectionDecided(id), None),
                        (Subject::MonthOver(id), None),
                        (Subject::MonthNotCharged(id), None),
                        (Subject::PartnershipEnded(id), None),
                        (Subject::PartGone(id), None),
                    ]);
                }
            }
        }
    }
    if !threads.is_empty() {
        let records = state.collaboration_requests().ok_or(UNWIRED)?;
        known.offered = records
            .offered_threads(state, conn, account, &threads)
            .await?;
        let ids = known.offered.iter().map(|(id, _)| *id);
        stands.extend(ids.map(|id| (Subject::ThreadOffered(id), None)));
    }
    if !stands.is_empty() {
        let blocks = state.block_check().ok_or(UNWIRED)?;
        let other = |(subject, by): &(Subject, Option<AccountId>)| match subject {
            Subject::PostCommented(_) => None,
            _ => *by,
        };
        stands = without_blocked(conn, blocks, account, stands, other).await?;
    }
    let ended = rows
        .iter()
        .filter(|row| stands.iter().all(|(subject, _)| *subject != row.subject))
        .map(|row| row.seq)
        .collect();
    Ok((ended, known))
}
