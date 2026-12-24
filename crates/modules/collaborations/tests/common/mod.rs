//! The collaborations module behind its routes, and requests to them.

#![allow(
    dead_code,
    unused_imports,
    reason = "shared test helpers used by different test targets"
)]

#[path = "../../../../ws-core/tests/support/site.rs"]
mod site;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use ws_collaborations::{Collaborations, RequestsOpen};
use ws_core::{AppState, FollowGraph, LookupFuture, parse_hex};
use ws_protocol::AccountId;

pub use site::*;

/// A stand-in for the social module's follows: the account of seed 2 follows
/// that of seed 1, and nobody else follows anybody.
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
            add(state.with_extension(RequestsOpen))
        })
        .await;
        for seed in 1..=people {
            site.person(seed).await;
            site.take_from(seed, "everyone").await;
        }
        site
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
