//! The words of the goal of a page, which an organisation and a project keep
//! in the same two columns of their own row.

use sqlx::{AssertSqlSafe, PgConnection};
use ws_protocol::AccountId;

use crate::{GoalWordRecords, GoalWords, GoalWordsRefused, LookupFuture, text::parse_description};

/// The [`GoalWordRecords`] of pages. It holds the table of the module that
/// keeps them, with the columns `id`, `goal`, `goal_public` and `removed_by`,
/// the cases that withhold the page.
#[derive(Debug, Clone, Copy)]
pub struct PageGoals(pub &'static str);

impl GoalWordRecords for PageGoals {
    fn read<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, Option<GoalWords>> {
        Box::pin(async move {
            let read = AssertSqlSafe(format!(
                "SELECT goal, goal_public, removed_by = '{{}}' FROM {}
                 WHERE id = $1 AND goal IS NOT NULL",
                self.0
            ));
            let read = sqlx::query_as::<_, (String, bool, bool)>(read);
            let found = read.bind(&page.as_bytes()[..]).fetch_optional(conn).await?;
            Ok(found.map(|(words, public, stands)| GoalWords {
                words,
                public,
                removed: false,
                shown: public && stands,
            }))
        })
    }

    /// The words follow the rules of a description, and are not empty.
    fn save<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        goal: Option<(Option<&'a str>, bool)>,
    ) -> LookupFuture<'a, Result<(), GoalWordsRefused>> {
        Box::pin(async move {
            let refuse = |why| Ok(Err(GoalWordsRefused::Invalid(why)));
            let hold = AssertSqlSafe(format!(
                "SELECT goal FROM {} WHERE id = $1 FOR UPDATE",
                self.0
            ));
            let hold = sqlx::query_scalar::<_, Option<String>>(hold);
            let held = hold.bind(&page.as_bytes()[..]).fetch_optional(&mut *conn);
            let Some(before) = held.await? else {
                return refuse("There is no such page.");
            };
            let words = match goal {
                Some((Some(new), _)) => match parse_description(new) {
                    Ok(new) => Some(new).filter(|new| !new.is_empty()),
                    Err(refused) => return refuse(refused.detail()),
                },
                Some((None, _)) => before,
                None => None,
            };
            if goal.is_some() && words.is_none() {
                return refuse("Say what the goal is for.");
            }
            let save = AssertSqlSafe(format!(
                "UPDATE {} SET goal = $2, goal_public = $3 WHERE id = $1",
                self.0
            ));
            let save = sqlx::query(save).bind(&page.as_bytes()[..]).bind(words);
            let save = save.bind(goal.is_some_and(|(_, public)| public));
            save.execute(conn).await?;
            Ok(Ok(()))
        })
    }
}
