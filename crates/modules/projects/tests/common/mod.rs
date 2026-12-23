//! The projects module behind its routes, and requests to them.

#![allow(
    dead_code,
    unused_imports,
    reason = "shared test helpers used by different test targets"
)]

#[path = "../../../../ws-core/tests/support/site.rs"]
mod site;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use ws_core::parse_hex;
use ws_projects::Projects;
use ws_protocol::AccountId;

pub use site::*;

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::with(pool, Projects::new()).await
    }

    /// `POST /projects` as `caller`, with the creation key of `key`.
    pub async fn create(&self, caller: AccountId, name: &str, about: &str, key: u8) -> Reply {
        let key = hex(&[key; 16]);
        let body = json!({"name": name, "description": about, "creation_key": key});
        self.tell("POST", caller, "", body).await
    }

    /// `PUT /projects/{id}` as `caller`, who read the words of [`Site::project_of`].
    pub async fn set_words(&self, caller: u8, project: &str, name: &str, about: &str) -> Reply {
        let old = json!({"name": "Alpha", "description": ""});
        let body = json!({"name": name, "description": about, "replaces": old});
        self.tell("PUT", account(caller), &format!("/{project}"), body)
            .await
    }

    /// The id of a new project of a new account `owner`.
    pub async fn project_of(&self, owner: u8) -> String {
        let owner = self.person(owner).await;
        let reply = self.create(owner, "Alpha", "", 1).await;
        reply.assert_status(StatusCode::CREATED);
        reply.body["id"].as_str().unwrap().to_owned()
    }

    /// Makes the new account of `seed` a member with `role`.
    pub async fn join(&self, project: &str, seed: u8, role: i16) -> AccountId {
        let person = self.person(seed).await;
        sqlx::query(
            "INSERT INTO projects.members (project, member_kind, member, role)
             VALUES ($1, 0, $2, $3)",
        )
        .bind(parse_hex::<16>(project.as_bytes()).unwrap())
        .bind(person.as_bytes())
        .bind(role)
        .execute(&self.pool)
        .await
        .unwrap();
        person
    }

    /// `POST /projects/{id}/invitations` as `caller`.
    pub async fn invite(
        &self,
        caller: AccountId,
        project: &str,
        target: AccountId,
        role: &str,
    ) -> Reply {
        let body = json!({"account": hex(target.as_bytes()), "role": role});
        let path = format!("/{project}/invitations");
        self.tell("POST", caller, &path, body).await
    }

    /// The path of a new open invitation, below `/projects`.
    pub async fn invited(
        &self,
        caller: AccountId,
        project: &str,
        target: AccountId,
        role: &str,
    ) -> String {
        let reply = self.invite(caller, project, target, role).await;
        reply.assert_status(StatusCode::CREATED);
        let id = reply.body["id"].as_str().unwrap();
        format!("/{project}/invitations/{id}")
    }

    /// `PUT /projects/{id}/members/{account}` as `caller`.
    pub async fn set_role(&self, caller: u8, project: &str, target: u8, role: &str) -> Reply {
        let path = member(project, target);
        self.tell("PUT", account(caller), &path, json!({"role": role}))
            .await
    }

    /// The role of `who`, as the page of `project` shows it to them.
    pub async fn role(&self, who: u8, project: &str) -> String {
        let reply = self.ask("GET", account(who), &format!("/{project}")).await;
        let body = reply.assert_status(StatusCode::OK);
        body["role"].as_str().unwrap().to_owned()
    }
}

/// The path of the member of `seed`, below `/projects`.
pub fn member(project: &str, seed: u8) -> String {
    format!("/{project}/members/{}", hex(account(seed).as_bytes()))
}
