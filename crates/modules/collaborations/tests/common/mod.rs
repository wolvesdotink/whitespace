//! The collaborations module behind its routes, and requests to them.

#![allow(
    dead_code,
    unused_imports,
    reason = "shared test helpers used by different test targets"
)]

#[path = "../../../../ws-core/tests/support/site.rs"]
mod site;
pub mod table;
pub mod work;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_collaborations::Collaborations;
use ws_core::{
    AppState, FollowGraph, FollowerBand, HeldProfile, LookupFuture, ProfileField, ProfileWords,
    PublishedProfiles, parse_hex,
};
use ws_protocol::AccountId;

pub use site::*;

/// A stand-in for the social module's follows: the account of seed 2 follows
/// that of seed 1, and nobody else follows anybody. The bands are what
/// [`Site::set_band`] says.
pub struct TestGraph;

impl FollowGraph for TestGraph {
    fn following<'a>(
        &'a self,
        _: &'a mut PgConnection,
        who: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let follows = *who == account(2);
        Box::pin(async move { Ok(follows.then(|| account(1)).into_iter().collect()) })
    }

    fn followers_among<'a>(
        &'a self,
        _: &'a mut PgConnection,
        who: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let followed = *who == account(1) && others.contains(&account(2));
        Box::pin(async move { Ok(followed.then(|| account(2)).into_iter().collect()) })
    }

    fn follower_bands<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<FollowerBand>> {
        Box::pin(async move {
            let mut bands = Vec::new();
            for account in accounts {
                let band: Option<i32> =
                    sqlx::query_scalar("SELECT band FROM test_social.bands WHERE account = $1")
                        .bind(&account.as_bytes()[..])
                        .fetch_optional(&mut *conn)
                        .await?;
                bands.push(FollowerBand::ALL[usize::try_from(band.unwrap_or(0)).unwrap()]);
            }
            Ok(bands)
        })
    }
}

/// A stand-in for the profiles: everybody shows one but the account of seed 9.
pub struct TestProfiles;

impl PublishedProfiles for TestProfiles {
    fn shown_among<'a>(
        &'a self,
        _: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let shown = accounts.iter().filter(|a| **a != account(9)).copied();
        let shown = shown.collect();
        Box::pin(async move { Ok(shown) })
    }

    fn lock_shown<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, Option<ProfileWords>> {
        Box::pin(async { Ok(None) })
    }

    fn held_profile<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: Option<&'a ProfileWords>,
    ) -> LookupFuture<'a, Option<HeldProfile>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: &'a ProfileWords,
        _: &'a [ProfileField],
        _: [u8; 16],
    ) -> LookupFuture<'a, Vec<ProfileField>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn lift<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

impl Site {
    /// The module, with the active accounts of the seeds 1 to `people`. All
    /// of them take requests from everyone.
    pub async fn start(pool: PgPool, people: u8) -> Self {
        Self::start_with(pool, people, |state| state).await
    }

    /// The same with what else the module takes from the state.
    pub async fn start_with(
        pool: PgPool,
        people: u8,
        add: impl FnOnce(AppState) -> AppState,
    ) -> Self {
        let site = Self::with_state(pool, Collaborations::new(), |state| {
            let state = state.with_follow_graph(TestGraph);
            add(state.with_published_profiles(TestProfiles))
        })
        .await;
        site.run(&["CREATE TABLE test_social.bands (account bytea PRIMARY KEY, band int)"])
            .await;
        for seed in 1..=people {
            site.person(seed).await;
            site.take_from(seed, "everyone").await;
        }
        site
    }

    /// Gives the followers of `seed` the band at `band` of them all.
    pub async fn set_band(&self, seed: u8, band: i32) {
        sqlx::query(
            "INSERT INTO test_social.bands VALUES ($1, $2)
             ON CONFLICT (account) DO UPDATE SET band = excluded.band",
        )
        .bind(&account(seed).as_bytes()[..])
        .bind(band)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// `seed` stands in the directory with `words`.
    pub async fn join(&self, seed: u8, words: Value) -> Reply {
        self.tell("PUT", account(seed), "/directory/entry", words)
            .await
    }

    /// Sets who may send `seed` requests.
    pub async fn take_from(&self, seed: u8, from: &str) {
        let body = json!({ "requests_from": from });
        let reply = self.tell("PUT", account(seed), "/requests-from", body);
        reply.await.assert_status(StatusCode::NO_CONTENT);
    }

    /// `from` sends `to` a request with the creation key of `key`.
    pub async fn request(&self, from: u8, to: u8, key: u8) -> Reply {
        let body = json!({
            "account": hex(account(to).as_bytes()),
            "title": format!("From {from}"),
            "brief": "Two photos.",
            "creation_key": hex(&[key; 16]),
        });
        self.tell("POST", account(from), "/requests", body).await
    }

    /// The id of a new request of `from` to `to`.
    pub async fn requested(&self, from: u8, to: u8, key: u8) -> String {
        let reply = self.request(from, to, key).await;
        let body = reply.assert_status(StatusCode::CREATED);
        body["id"].as_str().unwrap().to_owned()
    }

    /// Gives every request a follower count, as the hub writes it.
    pub async fn attach_figures(&self) {
        let sql = r#"UPDATE collaborations.requests SET figures = '{"followers": 2, "posts": []}'"#;
        sqlx::query(sql).execute(&self.pool).await.unwrap();
    }

    /// `POST /requests/{id}/{answer}` as `who`.
    pub async fn answer(&self, who: u8, id: &str, answer: &str) -> Reply {
        let path = format!("/requests/{id}/{answer}");
        self.ask("POST", account(who), &path).await
    }

    /// `DELETE /requests/{id}` as `who`.
    pub async fn withdraw(&self, who: u8, id: &str) -> Reply {
        let path = format!("/requests/{id}");
        self.ask("DELETE", account(who), &path).await
    }

    /// Whom the module told of the request `id`, and what, oldest first.
    pub async fn told(&self, id: &str) -> Vec<(AccountId, String)> {
        let told: Vec<(String, String)> = sqlx::query_as(
            "SELECT payload ->> 'account', payload ->> 'change' FROM ws_core.events
             WHERE topic = 'collaborations.changed' AND payload ->> 'request' = $1
             ORDER BY id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap();
        let account = |hex: &str| AccountId::from_bytes(parse_hex(hex.as_bytes()).unwrap());
        let told = told.into_iter();
        told.map(|(who, change)| (account(&who), change)).collect()
    }

    /// The ids and states in the list `sent` or `received` of `who`.
    pub async fn list(&self, who: u8, list: &str) -> Vec<(String, String)> {
        let path = format!("/requests/{list}");
        let reply = self.ask("GET", account(who), &path).await;
        let (ids, states) = (
            reply.column("requests", "id"),
            reply.column("requests", "state"),
        );
        let owned = |(id, state): (&str, &str)| (id.to_owned(), state.to_owned());
        ids.into_iter().zip(states).map(owned).collect()
    }

    /// Whether the page of `to` offers `from` the button.
    pub async fn reaches(&self, from: u8, to: u8) -> bool {
        let path = format!("/reach/{}", hex(account(to).as_bytes()));
        let reply = self.ask("GET", account(from), &path).await;
        reply.assert_status(StatusCode::OK)["reachable"] == true
    }
}
