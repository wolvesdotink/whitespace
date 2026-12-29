//! Where a post shows, who reads it there, and who decides it: section 3 of
//! `docs/decisions/0007-organisation-voice.md`.

use std::collections::HashMap;

use serde_json::json;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, ActingRole, AppState, Area, BlockCheck, PageKind, PageStanding, Pages,
    PlaceToPublish, ProjectsOpen, Reader, SignedRequest, Standing, TakenOffPage, Topic,
    acting_account, acts_for_none, acts_in, hex, lock_projects_to_publish, publish, read_as_member,
};
use ws_protocol::{AccountId, ContentId, KeyId};

use super::{Row, account_deleted, begin, in_batches, lock_post};
use crate::error::{Code, Failure};
use crate::routes::PostReaders;
use crate::text;

/// Where a post shows, or as a request asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Places {
    /// The organisation its author attached it to.
    pub(crate) organisation: Option<AccountId>,
    /// The project it belongs to.
    pub(crate) project: Option<AccountId>,
    /// Whether it is on its author's timeline.
    pub(crate) on_timeline: bool,
    /// Whether it is a highlight of its author, who puts it nowhere else.
    pub(crate) highlight: bool,
    /// Whether its author left the project while it was private.
    pub(crate) author_left: bool,
    /// Of a request alone: whether the author was told that only the members of
    /// the project read it.
    pub(crate) members_only: bool,
}

/// The columns of [`Places`].
pub(crate) type DbPlaces = (Option<Vec<u8>>, Option<Vec<u8>>, bool, bool, bool);

/// Who reads a page: everyone as its `standing` says, and somebody whom a read
/// is for as a `member`.
#[derive(Debug, Clone, Copy)]
struct Readers {
    standing: PageStanding,
    member: bool,
}

impl Readers {
    fn shown(self) -> bool {
        self.member || self.standing == PageStanding::Shown
    }

    fn is_private(self) -> bool {
        self.standing == PageStanding::Unverified
    }
}

type Standings = HashMap<AccountId, Readers>;

impl Places {
    /// The place of a post that names none.
    pub(crate) const TIMELINE: Self = Self {
        organisation: None,
        project: None,
        on_timeline: true,
        highlight: false,
        author_left: false,
        members_only: false,
    };

    /// The place of a highlight.
    pub(crate) const HIGHLIGHT: Self = Self {
        organisation: None,
        project: None,
        on_timeline: false,
        highlight: true,
        author_left: false,
        members_only: false,
    };

    pub(crate) fn from_db(
        (organisation, project, on_timeline, highlight, author_left): DbPlaces,
    ) -> Result<Self, Failure> {
        let page = |id: Option<Vec<u8>>| id.map(|id| text::account_from_db(&id)).transpose();
        Ok(Self {
            organisation: page(organisation)?,
            project: page(project)?,
            on_timeline,
            highlight,
            author_left,
            members_only: false,
        })
    }

    /// Those of these places where everyone reads a post of `account`, given
    /// the `standings` of the pages among them. `None` if there is none, for
    /// a post in the voice of an organisation whose page is not shown, and
    /// for every post in a private project, wherever else it stands.
    fn shown(self, account: &AccountId, standings: &Standings) -> Option<Self> {
        let shown = |page: &AccountId| standings.get(page).is_some_and(|page| page.shown());
        if (standings.contains_key(account) && !shown(account)) || self.is_closed(standings) {
            return None;
        }
        let public = Self {
            organisation: self.organisation.filter(shown),
            project: self.project.filter(shown),
            ..self
        };
        let anywhere = public.on_timeline
            || public.highlight
            || public.organisation.is_some()
            || public.project.is_some();
        anywhere.then_some(public)
    }

    /// Whether nobody whom the `standings` are for reads the post, wherever it
    /// stands: its project is private and they are no member, or it went public
    /// after the author left.
    fn is_closed(self, standings: &Standings) -> bool {
        self.project.is_some_and(|project| {
            standings.get(&project).is_none_or(|project| {
                if project.is_private() {
                    !project.member
                } else {
                    self.author_left
                }
            })
        })
    }
}

/// Who reads the pages among `ids`, everyone and `member`. A person's id is not
/// among the answers.
async fn standings(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    member: Option<&AccountId>,
    ids: &[AccountId],
) -> Result<Standings, Failure> {
    let mut found = Standings::new();
    if !ids.is_empty() {
        for pages in pages {
            let known = pages.known(conn, ids).await?;
            // Whoever asks reads what everyone reads.
            let closed = known
                .iter()
                .filter(|(_, standing)| *standing != PageStanding::Shown);
            let closed: Vec<AccountId> = closed.map(|(page, _)| *page).collect();
            let read = read_as_member(&[*pages], conn, member, &closed).await?;
            found.extend(known.into_iter().map(|(page, standing)| {
                let member = read.contains(&page);
                (page, Readers { standing, member })
            }));
        }
    }
    Ok(found)
}

/// Those of `posts` that are closed to `person` for the project they stand in,
/// see [`ws_core::PublishedPosts::closed_to`].
pub(crate) async fn closed_to(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    person: &AccountId,
    posts: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let ids: Vec<Vec<u8>> = posts.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>, bool)> = sqlx::query_as(
        "SELECT post_id, project, author_left FROM posts.posts
         WHERE post_id = ANY($1) AND project IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut posts = Vec::with_capacity(rows.len());
    for (post, project, author_left) in rows {
        let places = Places::from_db((None, project, false, false, author_left))?;
        posts.push((text::post_id_from_db(&post)?, places));
    }
    let projects: Vec<AccountId> = posts.iter().filter_map(|(_, at)| at.project).collect();
    let standings = standings(conn, pages, Some(person), &projects).await?;
    let closed = posts.into_iter().filter(|(_, at)| at.is_closed(&standings));
    Ok(closed.map(|(post, _)| post).collect())
}

/// For each of `posts`, given as its account and places, the places where
/// everyone reads it, or `member` in a project of theirs, or `None`. Every read
/// for anybody but the author asks here.
pub(crate) async fn shown(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    member: Option<&AccountId>,
    posts: &[(AccountId, Places)],
) -> Result<Vec<Option<Places>>, Failure> {
    let ids: Vec<AccountId> = posts.iter().flat_map(ids).collect();
    let standings = standings(conn, pages, member, &ids).await?;
    let shown = |(account, places): &(AccountId, Places)| places.shown(account, &standings);
    Ok(posts.iter().map(shown).collect())
}

/// Who reads each of `posts`, given as its account and places.
pub(super) async fn readers(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    posts: &[(AccountId, Places)],
) -> Result<Vec<PostReaders>, Failure> {
    let ids: Vec<AccountId> = posts.iter().flat_map(ids).collect();
    let standings = standings(conn, pages, None, &ids).await?;
    let readers = |(account, places): &(AccountId, Places)| {
        let speaks = standings.get(account).is_none_or(|page| page.shown());
        let project = places.project.and_then(|project| standings.get(&project));
        let of_project = project.is_some_and(|project| project.is_private() || !places.author_left);
        if places.shown(account, &standings).is_some() {
            PostReaders::Everyone
        } else if of_project && speaks {
            PostReaders::Project
        } else {
            PostReaders::Author
        }
    };
    Ok(posts.iter().map(readers).collect())
}

/// The ids that a post, given as its account and places, may be a page of.
fn ids((account, at): &(AccountId, Places)) -> impl Iterator<Item = AccountId> + use<> {
    [Some(*account), at.organisation, at.project]
        .into_iter()
        .flatten()
}

/// Everybody, or everybody who is signed in, as `reader` says, or one member of
/// a project.
pub(crate) struct Audience<'a> {
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) pages: Vec<&'a dyn Pages>,
    pub(crate) reader: Reader,
    /// Who reads their feed, with the blocks. They find neither their own posts
    /// there nor those of an account they block or that blocks them, also on a
    /// page they follow. No other list knows its reader.
    pub(crate) follower: Option<(&'a dyn BlockCheck, AccountId)>,
    /// Who reads what the members of their projects read.
    pub(crate) member: Option<AccountId>,
    /// Whether the list is of all an account published, for itself, also what
    /// nobody else reads. With a `member` it is for one of an organisation who is
    /// no admin, without what stands in a private project they are not in.
    pub(crate) own: bool,
    /// With `own`, only what this device key signed, the highlights too.
    pub(crate) device: Option<KeyId>,
}

impl Audience<'_> {
    /// Whether `id` is a page that this audience reads, or no page.
    pub(crate) async fn reads_page(
        &self,
        conn: &mut PgConnection,
        id: &AccountId,
    ) -> Result<bool, Failure> {
        let ids = std::slice::from_ref(id);
        let standings = standings(conn, &self.pages, self.member.as_ref(), ids).await?;
        Ok(standings.values().all(|page| page.shown()))
    }

    /// Those of `rows` that this audience reads, each with its public places
    /// alone. Leaves out the posts of accounts that are closed or deleted, of
    /// those that keep them from the reader and those not for the `follower`.
    pub(crate) async fn keep(
        &self,
        conn: &mut PgConnection,
        rows: Vec<Row>,
    ) -> Result<Vec<Row>, Failure> {
        if self.own {
            let Some(member) = &self.member else {
                return Ok(rows);
            };
            let ids: Vec<ContentId> = rows.iter().map(|row| row.post_id).collect();
            let closed = closed_to(conn, &self.pages, member, &ids).await?;
            let open = rows.into_iter().filter(|r| !closed.contains(&r.post_id));
            return Ok(open.collect());
        }
        let accounts: Vec<AccountId> = rows.iter().map(|row| row.account).collect();
        let mut unread = self.standing.hidden(conn, &accounts).await?;
        unread.extend(self.reader.closed_to(conn, &accounts).await?);
        if let Some((blocks, follower)) = self.follower {
            unread.extend(blocks.blocked_among(conn, &follower, &accounts).await?);
            unread.push(follower);
        }
        let posts: Vec<_> = rows.iter().map(|row| (row.account, row.places)).collect();
        let shown = shown(conn, &self.pages, self.member.as_ref(), &posts).await?;
        let rows = rows.into_iter().zip(shown);
        Ok(rows
            .filter(|(row, _)| !unread.contains(&row.account))
            .filter_map(|(row, places)| places.map(|places| Row { places, ..row }))
            .collect())
    }
}

/// The pages of `kind`, unless the hub has not opened attaching to them.
fn open_pages(state: &AppState, kind: PageKind) -> Option<&dyn Pages> {
    let open = kind != PageKind::Project || state.extension::<ProjectsOpen>().is_some();
    let mut pages = state.open_pages().into_iter();
    pages.find(|pages| open && pages.kind() == kind)
}

/// Refuses while no kind of page takes posts.
pub(crate) fn require_open(state: &AppState) -> Result<(), Failure> {
    let kinds = [PageKind::Organisation, PageKind::Project];
    let open = kinds.iter().any(|kind| open_pages(state, *kind).is_some());
    open.then_some(()).ok_or_else(page_not_found)
}

pub(super) fn page_not_found() -> Failure {
    Failure::refuse(
        Code::PageNotFound,
        "No organisation or project with this id takes this from the caller.",
    )
}

/// Takes the standing of `account`, which must not be deleted.
pub(super) async fn lock_standing(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<(), Failure> {
    let missing = Failure::Internal("the app has no account standing");
    let standing = state.account_standing().ok_or(missing)?;
    let standings = standing.lock_standing(conn, &[*account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    Ok(())
}

/// Shows the post `post_id` of the caller of `signed` at `wanted` and nowhere
/// else, and keeps the request. Its place in time stays. The caller must be a
/// member of each page that is new, whatever their role: of an organisation
/// whose page is public, and of a project that is not archived. An owner or
/// admin of an organisation that they act for ([`acting_account`]) says it for
/// a post in its voice, and then the organisation is the member. Said by somebody
/// who left the project, it counts once the project is public.
///
/// Locks the post id, the standing of the caller and of that organisation, the
/// rows of the organisation and of the project, shared, then the post's row:
/// [`author_left`] takes the last two in this order.
///
/// # Errors
///
/// `post_not_found` unless the account is the author of a post that is neither
/// deleted nor removed, and no highlight. `page_not_found` for a page the caller is no member
/// of or that ended meanwhile, and `page_not_public` for an organisation they are one of. For a
/// paid part whose money may still go back also `page_not_public` for a project that not everybody
/// reads, and `project_opens_later` for its own while that waits. `project_public` as [`lock_new`]
/// says.
pub(crate) async fn place(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
    wanted: Places,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let author = acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    let caller = signed.caller().account();
    lock_standing(state, &mut tx, &caller).await?;
    let now: Option<DbPlaces> = sqlx::query_as(
        "SELECT organisation, project, on_timeline, highlight, author_left FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND withheld_by IS NULL
             AND NOT highlight",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let now = now
        .map(Places::from_db)
        .transpose()?
        .ok_or_else(post_not_found)?;
    // Asked before a lock too: the refusals below would tell an editor whom
    // nobody named of the organisation's projects.
    if !moves(state, &mut tx, (&caller, &author), now, wanted).await? {
        return Err(acts_for_none().into());
    }
    if author != caller && wanted.organisation.is_some() {
        return Err(page_not_found());
    }
    // Of a paid part too, while the side that paid can object.
    let draft = wanted.project.is_some().then_some(post_id);
    lock_new(state, &mut tx, &author, wanted, Some(now), draft).await?;
    if !moves(state, &mut tx, (&caller, &author), now, wanted).await? {
        return Err(acts_for_none().into());
    }
    let stays = |page: Option<AccountId>, now| page.filter(|_| page == now);
    let project = stays(wanted.project, now.project);
    let known: Vec<AccountId> = project.into_iter().collect();
    let known = standings(&mut tx, &state.pages(), None, &known).await?;
    let is_private = known.values().any(|project| project.is_private());
    // Of an organisation's post the hub does not keep who placed it: they may
    // delete their account, and the post stays.
    let request = (author == caller).then(|| {
        let request = signed.signed_parts();
        json!({
            "key_id": text::hex(signed.caller().key_id().as_bytes()),
            "signature": text::base64(request.signature),
            "method": request.method,
            "path": request.path,
            "query": request.query,
            "body": text::base64(request.body),
        })
        .to_string()
    });
    // The post id's lock keeps everything off the row but the end of a page and
    // of a membership.
    let moved = sqlx::query(
        "UPDATE posts.posts
         SET organisation = $2, project = $3, on_timeline = $4, placed_with = $5,
             author_left = author_left AND $8
         WHERE post_id = $1 AND ($6 IS NULL OR organisation = $6)
             AND ($7 IS NULL OR project = $7)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(wanted.organisation.map(|page| page.as_bytes().to_vec()))
    .bind(wanted.project.map(|page| page.as_bytes().to_vec()))
    .bind(wanted.on_timeline)
    .bind(request)
    .bind(stays(wanted.organisation, now.organisation).map(|page| page.as_bytes().to_vec()))
    .bind(project.map(|page| page.as_bytes().to_vec()))
    .bind(is_private)
    .execute(&mut *tx)
    .await?;
    if moved.rows_affected() == 0 {
        return Err(page_not_found());
    }
    tx.commit().await?;
    Ok(())
}

/// Whether `person` decides that a post of `author` which shows on `now` shows
/// on `wanted`: their own, or that of an organisation of which they are an
/// owner or admin. An editor of it whom it named moves its posts into and out
/// of the projects they act in, and says nothing about its timeline. The caller
/// knows that they are at least an editor.
async fn moves(
    state: &AppState,
    conn: &mut PgConnection,
    (person, author): (&AccountId, &AccountId),
    now: Places,
    wanted: Places,
) -> Result<bool, Failure> {
    if person == author {
        return Ok(true);
    }
    let Some(roles) = state.acts_for() else {
        return Ok(false);
    };
    if roles
        .holds_role(conn, person, author, ActingRole::Admin)
        .await?
    {
        return Ok(true);
    }
    let projects: Vec<AccountId> = now.project.into_iter().chain(wanted.project).collect();
    for project in &projects {
        if !acts_in(state, conn, person, author, project.as_bytes()).await? {
            return Ok(false);
        }
    }
    Ok(!projects.is_empty() && now.on_timeline == wanted.on_timeline)
}

/// Starts a change of what the hub says about the post `post_id`, by its author
/// who signed, or by an editor of an organisation that they act for
/// ([`acting_account`]), and returns that account. Its place in time stays. The
/// hub keeps no request for it. Locks the post id, then the standing of the
/// caller and of that organisation. The caller locks the post's row.
async fn begin_change(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
) -> Result<(Transaction<'static, Postgres>, AccountId), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let author = acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    lock_standing(state, &mut tx, &signed.caller().account()).await?;
    Ok((tx, author))
}

fn post_not_found() -> Failure {
    Failure::refuse(Code::PostNotFound, "No post of this account has this id.")
}

/// Gives the post `post_id` the `topic`, or none, see [`begin_change`].
///
/// # Errors
///
/// `post_not_found` unless the account is the author of a post that is neither
/// deleted nor removed. `topic_removed` for a topic that a moderator took off
/// it, see [`take_topic`].
pub(crate) async fn set_topic(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
    topic: Option<Topic>,
) -> Result<(), Failure> {
    let (mut tx, author) = begin_change(state, signed, post_id).await?;
    let removed: Option<bool> = sqlx::query_scalar(
        "UPDATE posts.posts SET topic = $3
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND withheld_by IS NULL
         RETURNING coalesce($3 = ANY(topics_removed), false)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(topic.map(Topic::as_str))
    .fetch_optional(&mut *tx)
    .await?;
    if removed.ok_or_else(post_not_found)? {
        return Err(Failure::refuse(
            Code::TopicRemoved,
            "A moderator took this topic off the post. Give it another one, or contest the \
             decision.",
        ));
    }
    Ok(tx.commit().await?)
}

/// Says that the post `post_id` is about the place `area`, or about none, see
/// [`begin_change`].
///
/// # Errors
///
/// `post_not_found` unless the account is the author of a post that is neither
/// deleted nor removed. `area_removed` for a place that a moderator took off
/// it, see [`take_area`].
pub(crate) async fn set_area(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
    area: Option<Area>,
) -> Result<(), Failure> {
    let (mut tx, author) = begin_change(state, signed, post_id).await?;
    let removed: Option<bool> = sqlx::query_scalar(
        "UPDATE posts.posts SET area = $3
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND withheld_by IS NULL
         RETURNING coalesce($3 = ANY(areas_removed), false)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(area.map(Area::id))
    .fetch_optional(&mut *tx)
    .await?;
    if removed.ok_or_else(post_not_found)? {
        return Err(Failure::refuse(
            Code::AreaRemoved,
            "A moderator took this place off the post. Give it another one, or contest the \
             decision.",
        ));
    }
    Ok(tx.commit().await?)
}

/// Takes `topic` off the post, see [`ws_core::PublishedPosts::take_topic`].
pub(crate) async fn take_topic(
    conn: &mut PgConnection,
    post_id: &ContentId,
    topic: &str,
) -> Result<bool, Failure> {
    lock_post(conn, post_id).await?;
    let taken = sqlx::query(
        "UPDATE posts.posts SET topic = NULL, topics_removed = topics_removed || topic
         WHERE post_id = $1 AND topic = $2 AND NOT deleted AND NOT kept AND withheld_by IS NULL",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(topic)
    .execute(conn)
    .await?;
    Ok(taken.rows_affected() > 0)
}

/// Undoes [`take_topic`], see [`ws_core::PublishedPosts::give_topic`].
pub(crate) async fn give_topic(
    conn: &mut PgConnection,
    post_id: &ContentId,
    topic: &str,
) -> Result<(), Failure> {
    lock_post(conn, post_id).await?;
    sqlx::query(
        "UPDATE posts.posts
         SET topic = coalesce(topic, $2), topics_removed = array_remove(topics_removed, $2)
         WHERE post_id = $1 AND NOT deleted AND $2 = ANY(topics_removed)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(topic)
    .execute(conn)
    .await?;
    Ok(())
}

/// Takes the place `area` off the post, see [`ws_core::PublishedPosts::take_area`].
pub(crate) async fn take_area(
    conn: &mut PgConnection,
    post_id: &ContentId,
    area: &str,
) -> Result<bool, Failure> {
    lock_post(conn, post_id).await?;
    let taken = sqlx::query(
        "UPDATE posts.posts SET area = NULL, areas_removed = areas_removed || area
         WHERE post_id = $1 AND area = $2 AND NOT deleted AND NOT kept AND withheld_by IS NULL",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(area)
    .execute(conn)
    .await?;
    Ok(taken.rows_affected() > 0)
}

/// Undoes [`take_area`], see [`ws_core::PublishedPosts::give_area`].
pub(crate) async fn give_area(
    conn: &mut PgConnection,
    post_id: &ContentId,
    area: &str,
) -> Result<(), Failure> {
    lock_post(conn, post_id).await?;
    sqlx::query(
        "UPDATE posts.posts
         SET area = coalesce(area, $2), areas_removed = array_remove(areas_removed, $2)
         WHERE post_id = $1 AND NOT deleted AND $2 = ANY(areas_removed)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(area)
    .execute(conn)
    .await?;
    Ok(())
}

/// See [`ws_core::PublishedPosts::private_project`].
pub(crate) async fn private_project(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    post_id: &ContentId,
) -> Result<Option<AccountId>, Failure> {
    let project: Option<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT project FROM posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    let Some(project) = project.flatten() else {
        return Ok(None);
    };
    let project = text::account_from_db(&project)?;
    let known = standings(conn, pages, None, &[project]).await?;
    let is_private = known.get(&project).is_none_or(|page| page.is_private());
    Ok(is_private.then_some(project))
}

/// See [`ws_core::PublishedPosts::author_left`].
pub(crate) async fn author_left(
    conn: &mut PgConnection,
    project: &[u8; 16],
    author: &AccountId,
    left: bool,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE posts.posts SET author_left = $3
         WHERE post_id IN (
             SELECT post_id FROM posts.posts
             WHERE project = $1 AND account = $2 AND author_left <> $3
             ORDER BY seq DESC FOR UPDATE)",
    )
    .bind(&project[..])
    .bind(&author.as_bytes()[..])
    .bind(left)
    .execute(conn)
    .await?;
    Ok(())
}

/// Refuses the pages of `wanted` that `author`, a person, or an organisation
/// for a project alone, is no member of and that the post is not on `now`. Locks the rows of the
/// others, so that they take the post until the transaction ends, and with
/// `draft` the project that this one takes public, which shows no paid part
/// before its day, as no other project does that is not public. If the author was
/// told that only the members of the project read the post, refuses one that is
/// public, unless the request shows the post nowhere new. The caller
/// holds the standing of an author who names pages.
pub(super) async fn lock_new(
    state: &AppState,
    tx: &mut Transaction<'static, Postgres>,
    author: &AccountId,
    wanted: Places,
    now: Option<Places>,
    draft: Option<&ContentId>,
) -> Result<(), Failure> {
    if let Some(organisation) = wanted.organisation
        && now.and_then(|now| now.organisation) != wanted.organisation
    {
        let pages = open_pages(state, PageKind::Organisation).ok_or_else(page_not_found)?;
        let public = pages.lock_public(tx, &organisation).await?;
        // Read under the lock, if there is one: a member removed since is none.
        if !pages.has_member(tx, &organisation, author).await? {
            return Err(page_not_found());
        }
        if !public {
            return Err(Failure::refuse(
                Code::PageNotPublic,
                "Posts are attached to an organisation while its page is public.",
            ));
        }
    }
    let (project, old) = (wanted.project, now.and_then(|now| now.project));
    // Whether it shows somewhere new: also in the project that its author left.
    let adds = old != project
        || now.is_none_or(|now| {
            let organisation = wanted.organisation.is_some();
            now.author_left
                || (wanted.on_timeline && !now.on_timeline)
                || (organisation && wanted.organisation != now.organisation)
        });
    let private = project.filter(|_| wanted.members_only && adds);
    // One that the post stays in is locked too when the request depends on it.
    let leaves = old.filter(|_| old != project || private.is_some());
    let project = project.filter(|_| old != project);
    let is_open = open_pages(state, PageKind::Project).and(state.project_places());
    if project.is_some() && is_open.is_none() {
        return Err(page_not_found());
    }
    let (to, from) = (project.as_ref(), leaves.as_ref());
    match lock_projects_to_publish(state, tx, author, to, private.as_ref(), from, draft).await? {
        PlaceToPublish::Open => Ok(()),
        PlaceToPublish::Public => Err(Failure::refuse(
            Code::ProjectPublic,
            "The project is public now, and the author was told that only its members read the post.",
        )),
        PlaceToPublish::Closed => Err(page_not_found()),
        PlaceToPublish::OpensAt(at) => Err(Failure::opens_later(at)),
        PlaceToPublish::Hidden => Err(Failure::refuse(
            Code::PageNotPublic,
            "A paid part shows in no other project than its own that only members read.",
        )),
    }
}

/// Takes the post `post_id` off `page`, which the caller of `signed` owns or
/// is an admin of, and changes nothing if it is not there. So does the caller
/// off a project of the organisation that they act for there ([`acts_in`]).
/// Off a private project, or one its author left while it was private, it shows
/// nowhere: only its author makes it public. Its author hears of it, unless they
/// did it. That a decision withholds the post changes nothing: they may not know
/// of it.
///
/// Locks as [`place`], but the post's row last, and with the caller's standing
/// that of the organisation they act for.
///
/// # Errors
///
/// `page_not_found` for everybody else.
pub(crate) async fn detach(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
    page: &AccountId,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let member = acting_account(state, &mut tx, signed, ActingRole::Member).await?;
    let caller = signed.caller().account();
    if !acts_in(state, &mut tx, &caller, &member, page.as_bytes()).await? {
        return Err(acts_for_none().into());
    }
    lock_standing(state, &mut tx, &caller).await?;
    let mut manages = false;
    if let (Some(_), Some(roles)) = (open_pages(state, PageKind::Organisation), state.acts_for()) {
        // Without a lock first: a stranger must not wait for the page.
        let role = ActingRole::Admin;
        manages = roles.holds_role(&mut tx, &caller, page, role).await?
            && roles.acts_for(&mut tx, &caller, page, role).await?;
    }
    let of = if manages {
        PageKind::Organisation
    } else {
        PageKind::Project
    };
    let mut private = false;
    if let (false, Some(pages), Some(projects)) = (
        manages,
        open_pages(state, PageKind::Project),
        state.project_places(),
    ) {
        manages = projects.manages(&mut tx, &member, page.as_bytes()).await?
            // Again under the project's lock, for whom the organisation named.
            && acts_in(state, &mut tx, &caller, &member, page.as_bytes()).await?;
        // Read under the lock: the project stays private until the commit.
        let known = standings(&mut tx, &[pages], None, &[*page]).await?;
        private = known.get(page).is_some_and(|page| page.is_private());
    }
    if !manages {
        return Err(page_not_found());
    }
    let taken: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "UPDATE posts.posts
         SET organisation = CASE WHEN organisation = $2 OR $3 OR author_left AND project = $2
                                 THEN NULL ELSE organisation END,
             project = CASE WHEN project = $2 THEN NULL ELSE project END,
             on_timeline = on_timeline AND NOT ($3 OR author_left AND project IS NOT DISTINCT FROM $2)
         WHERE post_id = $1 AND (organisation = $2 OR project = $2)
         RETURNING account, delete_on_lift",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&page.as_bytes()[..])
    .bind(private)
    .fetch_optional(&mut *tx)
    .await?;
    // One that its author deleted and a case keeps is gone to them.
    if let Some((author, false)) = taken
        && ![&caller, &member]
            .iter()
            .any(|by| by.as_bytes()[..] == author[..])
    {
        let event = TakenOffPage {
            content_id: post_id.to_text(),
            is_story: false,
            account: hex(&author),
            page: hex(page.as_bytes()),
            of,
        };
        let published = publish(&mut tx, &event).await;
        published.map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    tx.commit().await?;
    Ok(())
}

/// Takes every post off `project`, which is deleted. As in [`detach`], those
/// of one that `was_public` stay where else they stand, unless their author
/// left it before, and the others show nowhere.
pub(crate) async fn leave_project(
    pool: &PgPool,
    project: &AccountId,
    was_public: bool,
) -> Result<(), Failure> {
    let sql = if was_public {
        "UPDATE posts.posts SET project = NULL,
             organisation = CASE WHEN NOT author_left THEN organisation END,
             on_timeline = on_timeline AND NOT author_left
         WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE project = $1
             ORDER BY seq DESC LIMIT $2 FOR UPDATE)"
    } else {
        "UPDATE posts.posts SET project = NULL, organisation = NULL, on_timeline = false
         WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE project = $1
             ORDER BY seq DESC LIMIT $2 FOR UPDATE)"
    };
    in_batches(pool, sql, project).await
}
