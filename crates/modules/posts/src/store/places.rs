//! Where a post shows, who reads it there, and who decides it: section 3 of
//! `docs/decisions/0007-organisation-voice.md`.

use std::collections::HashMap;

use serde_json::json;
use sqlx::{PgConnection, PgPool};
use ws_core::{
    AccountStanding, ActingRole, AppState, BlockCheck, PageKind, PageStanding, Pages, ProjectsOpen,
    Reader, SignedRequest, Standing, acting_account,
};
use ws_protocol::{AccountId, ContentId};

use super::{Row, account_deleted, begin, in_batches, lock_post};
use crate::error::{Code, Failure};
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
}

/// The columns of [`Places`].
pub(crate) type DbPlaces = (Option<Vec<u8>>, Option<Vec<u8>>, bool);

impl Places {
    pub(crate) fn from_db((organisation, project, on_timeline): DbPlaces) -> Result<Self, Failure> {
        let page = |id: Option<Vec<u8>>| id.map(|id| text::account_from_db(&id)).transpose();
        Ok(Self {
            organisation: page(organisation)?,
            project: page(project)?,
            on_timeline,
        })
    }

    /// Those of these places where everyone reads a post of `account`, given
    /// the `standings` of the pages among them. `None` if there is none, for
    /// a post in the voice of an organisation whose page is not shown, and
    /// for every post in a private project, wherever else it stands.
    fn public(
        self,
        account: &AccountId,
        standings: &HashMap<AccountId, PageStanding>,
    ) -> Option<Self> {
        let shown = |page: &AccountId| standings.get(page) == Some(&PageStanding::Shown);
        let private = |project: AccountId| {
            !matches!(
                standings.get(&project),
                Some(PageStanding::Shown | PageStanding::Withheld)
            )
        };
        if (standings.contains_key(account) && !shown(account)) || self.project.is_some_and(private)
        {
            return None;
        }
        let public = Self {
            organisation: self.organisation.filter(shown),
            project: self.project.filter(shown),
            on_timeline: self.on_timeline,
        };
        (public.on_timeline || public.organisation.is_some() || public.project.is_some())
            .then_some(public)
    }
}

/// Who reads the pages among `ids`. A person's id is not among the answers.
async fn standings(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    ids: &[AccountId],
) -> Result<HashMap<AccountId, PageStanding>, Failure> {
    let mut found = HashMap::new();
    if !ids.is_empty() {
        for pages in pages {
            found.extend(pages.known(conn, ids).await?);
        }
    }
    Ok(found)
}

/// For each of `posts`, given as its account and places, the places where
/// everyone reads it, or `None`. Every read for anybody but the author asks
/// here.
pub(crate) async fn public(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    posts: &[(AccountId, Places)],
) -> Result<Vec<Option<Places>>, Failure> {
    let ids: Vec<AccountId> = posts
        .iter()
        .flat_map(|(account, at)| [Some(*account), at.organisation, at.project])
        .flatten()
        .collect();
    let standings = standings(conn, pages, &ids).await?;
    let public = |(account, places): &(AccountId, Places)| places.public(account, &standings);
    Ok(posts.iter().map(public).collect())
}

/// Everybody, or everybody who is signed in, as `reader` says.
pub(crate) struct Audience<'a> {
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) pages: Vec<&'a dyn Pages>,
    pub(crate) reader: Reader,
    /// Who reads their feed, with the blocks. They find neither their own posts
    /// there nor those of an account they block or that blocks them, also on a
    /// page they follow. No other list knows its reader.
    pub(crate) follower: Option<(&'a dyn BlockCheck, AccountId)>,
}

impl Audience<'_> {
    /// Whether `id` is a page that everyone reads, or no page.
    pub(crate) async fn reads_page(
        &self,
        conn: &mut PgConnection,
        id: &AccountId,
    ) -> Result<bool, Failure> {
        let standings = standings(conn, &self.pages, std::slice::from_ref(id)).await?;
        Ok(standings.values().all(|s| *s == PageStanding::Shown))
    }

    /// Those of `rows` that this audience reads, each with its public places
    /// alone. Leaves out the posts of accounts that are closed or deleted, of
    /// those that keep them from the reader and those not for the `follower`.
    pub(crate) async fn keep(
        &self,
        conn: &mut PgConnection,
        rows: Vec<Row>,
    ) -> Result<Vec<Row>, Failure> {
        let accounts: Vec<AccountId> = rows.iter().map(|row| row.account).collect();
        let mut unread = self.standing.hidden(conn, &accounts).await?;
        unread.extend(self.reader.closed_to(conn, &accounts).await?);
        if let Some((blocks, follower)) = self.follower {
            unread.extend(blocks.blocked_among(conn, &follower, &accounts).await?);
            unread.push(follower);
        }
        let posts: Vec<_> = rows.iter().map(|row| (row.account, row.places)).collect();
        let public = public(conn, &self.pages, &posts).await?;
        let rows = rows.into_iter().zip(public);
        Ok(rows
            .filter(|(row, _)| !unread.contains(&row.account))
            .filter_map(|(row, places)| places.map(|places| Row { places, ..row }))
            .collect())
    }
}

/// The pages of `kind`, unless the hub has not opened attaching to them.
fn open_pages(state: &AppState, kind: PageKind) -> Option<&dyn Pages> {
    let open = kind != PageKind::Project || state.extension::<ProjectsOpen>().is_some();
    let mut pages = state.pages().into_iter();
    pages.find(|pages| open && pages.kind() == kind)
}

/// Refuses while no kind of page takes posts.
pub(crate) fn require_open(state: &AppState) -> Result<(), Failure> {
    let kinds = [PageKind::Organisation, PageKind::Project];
    let open = kinds.iter().any(|kind| open_pages(state, *kind).is_some());
    open.then_some(()).ok_or_else(page_not_found)
}

fn page_not_found() -> Failure {
    Failure::refuse(
        Code::PageNotFound,
        "No organisation or project with this id takes this from the caller.",
    )
}

/// Takes the post id's lock, then the standing of the caller of `signed`, who
/// must not be deleted.
async fn lock_for(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    post_id: &ContentId,
) -> Result<AccountId, Failure> {
    let caller = signed.caller().account();
    lock_post(conn, post_id).await?;
    let standings = standing.lock_standing(conn, &[caller]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    Ok(caller)
}

/// Shows the post `post_id` of the caller of `signed` at `wanted` and nowhere
/// else, and keeps the request. Its place in time stays. The caller must be a
/// member of each page that is new, whatever their role: of an organisation
/// whose page is public, and of a project that is not archived.
///
/// Locks the post id, the caller's standing, the post's row, then the rows of
/// the organisation and of the project, shared.
///
/// # Errors
///
/// `post_not_found` unless the caller is the author of a post that is neither
/// deleted nor removed. `page_not_found` for a page the caller is no member
/// of, and `page_not_public` for an organisation they are one of.
pub(crate) async fn place(
    state: &AppState,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    post_id: &ContentId,
    wanted: Places,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    let caller = lock_for(&mut tx, standing, signed, post_id).await?;
    let now: Option<DbPlaces> = sqlx::query_as(
        "SELECT organisation, project, on_timeline FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND withheld_by IS NULL
         FOR UPDATE",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&caller.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let now = now.map(Places::from_db).transpose()?.ok_or_else(|| {
        Failure::refuse(Code::PostNotFound, "No post of this account has this id.")
    })?;
    if let Some(organisation) = wanted.organisation
        && now.organisation != wanted.organisation
    {
        let pages = open_pages(state, PageKind::Organisation).ok_or_else(page_not_found)?;
        let public = pages.lock_public(&mut tx, &organisation).await?;
        // Read under the lock, if there is one: a member removed since is none.
        if !pages.has_member(&mut tx, &organisation, &caller).await? {
            return Err(page_not_found());
        }
        if !public {
            return Err(Failure::refuse(
                Code::PageNotPublic,
                "Posts are attached to an organisation while its page is public.",
            ));
        }
    }
    if let Some(project) = wanted.project
        && now.project != wanted.project
    {
        let projects = open_pages(state, PageKind::Project).and(state.project_places());
        let projects = projects.ok_or_else(page_not_found)?;
        let may_post = projects.may_post(&mut tx, &caller, project.as_bytes());
        if !may_post.await? {
            return Err(page_not_found());
        }
    }
    let request = signed.signed_parts();
    let request = json!({
        "key_id": text::hex(signed.caller().key_id().as_bytes()),
        "signature": text::base64(request.signature),
        "method": request.method,
        "path": request.path,
        "query": request.query,
        "body": text::base64(request.body),
    });
    sqlx::query(
        "UPDATE posts.posts
         SET organisation = $2, project = $3, on_timeline = $4, placed_with = $5
         WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(wanted.organisation.map(|page| page.as_bytes().to_vec()))
    .bind(wanted.project.map(|page| page.as_bytes().to_vec()))
    .bind(wanted.on_timeline)
    .bind(request.to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Takes the post `post_id` off `page`, which the caller of `signed` owns or
/// is an admin of, and changes nothing if it is not there. So does the caller
/// off a project of the organisation that they act for ([`acting_account`]).
/// Off a private project it shows nowhere: only its author makes it public.
///
/// Locks as [`place`], but the post's row last, and with the caller's standing
/// that of the organisation they act for.
///
/// # Errors
///
/// `page_not_found` for everybody else.
pub(crate) async fn detach(
    state: &AppState,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    post_id: &ContentId,
    page: &AccountId,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let member = acting_account(state, &mut tx, signed, ActingRole::Admin).await?;
    let caller = lock_for(&mut tx, standing, signed, post_id).await?;
    let mut manages = false;
    if let (Some(_), Some(roles)) = (open_pages(state, PageKind::Organisation), state.acts_for()) {
        // Without a lock first: a stranger must not wait for the page.
        let role = ActingRole::Admin;
        manages = roles.holds_role(&mut tx, &caller, page, role).await?
            && roles.acts_for(&mut tx, &caller, page, role).await?;
    }
    let mut private = false;
    if let (false, Some(pages), Some(projects)) = (
        manages,
        open_pages(state, PageKind::Project),
        state.project_places(),
    ) {
        manages = projects.manages(&mut tx, &member, page.as_bytes()).await?;
        // Read under the lock: the project stays private until the commit.
        let known = standings(&mut tx, &[pages], &[*page]).await?;
        private = known.get(page) == Some(&PageStanding::Unverified);
    }
    if !manages {
        return Err(page_not_found());
    }
    sqlx::query(
        "UPDATE posts.posts
         SET organisation = CASE WHEN organisation = $2 OR $3 THEN NULL ELSE organisation END,
             project = CASE WHEN project = $2 THEN NULL ELSE project END,
             on_timeline = on_timeline AND NOT $3
         WHERE post_id = $1 AND (organisation = $2 OR project = $2)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&page.as_bytes()[..])
    .bind(private)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Takes every post off `project`, which is deleted. As in [`detach`], those
/// of one that `was_public` stay where else they stand, and the others show
/// nowhere.
pub(crate) async fn leave_project(
    pool: &PgPool,
    project: &AccountId,
    was_public: bool,
) -> Result<(), Failure> {
    let sql = if was_public {
        "UPDATE posts.posts SET project = NULL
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
