//! Where a post shows, who reads it there, and who decides it: section 3 of
//! `docs/decisions/0007-organisation-voice.md`.

use std::collections::HashMap;

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, PageStanding, Pages, Reader};
use ws_protocol::AccountId;

use super::{Row, in_batches};
use crate::error::Failure;
use crate::text;

/// Where a post shows.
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
    /// alone. Leaves out the posts of accounts that are closed or deleted and
    /// of those that keep them from the reader.
    pub(crate) async fn keep(
        &self,
        conn: &mut PgConnection,
        rows: Vec<Row>,
    ) -> Result<Vec<Row>, Failure> {
        let accounts: Vec<AccountId> = rows.iter().map(|row| row.account).collect();
        let mut unread = self.standing.hidden(conn, &accounts).await?;
        unread.extend(self.reader.closed_to(conn, &accounts).await?);
        let posts: Vec<_> = rows.iter().map(|row| (row.account, row.places)).collect();
        let public = public(conn, &self.pages, &posts).await?;
        let rows = rows.into_iter().zip(public);
        Ok(rows
            .filter(|(row, _)| !unread.contains(&row.account))
            .filter_map(|(row, places)| places.map(|places| Row { places, ..row }))
            .collect())
    }
}

/// Takes every post off `project`, which is deleted. Those of one that
/// `was_public` stay where else they stand. The others show nowhere: only
/// their authors make them public.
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
