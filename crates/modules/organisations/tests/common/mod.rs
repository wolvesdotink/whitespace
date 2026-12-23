//! The organisations module behind its routes, and requests to them.

#![allow(
    dead_code,
    unused_imports,
    reason = "shared test helpers used by different test targets"
)]

#[path = "../../../../ws-core/tests/support/site.rs"]
mod site;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::parse_hex;
use ws_organisations::Organisations;
use ws_protocol::AccountId;

pub use site::*;

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::with_state(pool, Organisations::new(), |state| {
            state.with_reading_access(ws_core::ReadableByAll)
        })
        .await
    }

    /// `POST /organisations` as `caller`, with the creation key of `key`.
    pub async fn create(&self, caller: AccountId, name: &str, about: &str, key: u8) -> Reply {
        let key = hex(&[key; 16]);
        let body = json!({"name": name, "description": about, "creation_key": key});
        self.tell("POST", caller, "", body).await
    }

    /// The id of a new organisation of a new account `owner`.
    pub async fn org_of(&self, owner: u8) -> String {
        let owner = self.person(owner).await;
        let reply = self.create(owner, "Acme", "", 1).await;
        reply.assert_status(StatusCode::CREATED);
        reply.body["id"].as_str().unwrap().to_owned()
    }

    /// Makes the new account of `seed` a member with `role`.
    pub async fn join(&self, org: &str, seed: u8, role: i16) -> AccountId {
        let person = self.person(seed).await;
        sqlx::query(
            "INSERT INTO organisations.members (organisation, account, role)
             VALUES ($1, $2, $3)",
        )
        .bind(parse_hex::<16>(org.as_bytes()).unwrap())
        .bind(person.as_bytes())
        .bind(role)
        .execute(&self.pool)
        .await
        .unwrap();
        person
    }

    /// `POST /organisations/{id}/invitations` as `caller`.
    pub async fn invite(
        &self,
        caller: AccountId,
        org: &str,
        target: AccountId,
        role: &str,
    ) -> Reply {
        let body = json!({"account": hex(target.as_bytes()), "role": role});
        let path = format!("/{org}/invitations");
        self.tell("POST", caller, &path, body).await
    }

    /// The path of a new open invitation, below `/organisations`.
    pub async fn invited(
        &self,
        caller: AccountId,
        org: &str,
        target: AccountId,
        role: &str,
    ) -> String {
        let reply = self.invite(caller, org, target, role).await;
        reply.assert_status(StatusCode::CREATED);
        let id = reply.body["id"].as_str().unwrap();
        format!("/{org}/invitations/{id}")
    }

    /// `PUT /organisations/{id}/members/{account}` as `caller`.
    pub async fn set_role(&self, caller: u8, org: &str, target: u8, role: &str) -> Reply {
        let path = member(org, target);
        self.tell("PUT", account(caller), &path, json!({"role": role}))
            .await
    }

    /// `PUT /organisations/{id}` as `caller`, who read the words of [`Site::org_of`].
    pub async fn set_words(&self, caller: u8, org: &str, name: &str, about: &str) -> Reply {
        let old = json!({"name": "Acme", "description": ""});
        let body = json!({"name": name, "description": about, "replaces": old});
        self.tell("PUT", account(caller), &format!("/{org}"), body)
            .await
    }

    /// `PUT /organisations/{id}/legal-notice` with [`notice`] as `caller`.
    pub async fn set_notice(&self, caller: u8, org: &str) -> Reply {
        let path = format!("/{org}/legal-notice");
        self.tell("PUT", account(caller), &path, notice()).await
    }

    /// `PUT /organisations/{id}/website` as `caller`.
    pub async fn set_website(&self, caller: u8, org: &str, website: &str) -> Reply {
        let path = format!("/{org}/website");
        self.tell("PUT", account(caller), &path, json!({"website": website}))
            .await
    }
}

/// A legal notice.
pub fn notice() -> Value {
    json!({
        "entity": "Acme UG",
        "address": "1 Example Street\nExample Town",
        "contact": "office@example.org",
    })
}

/// The path of the member of `seed`, below `/organisations`.
pub fn member(org: &str, seed: u8) -> String {
    format!("/{org}/members/{}", hex(account(seed).as_bytes()))
}
