//! What other accounts did, in the notifications of the account it was done
//! to, with the real comments, social, organisations and projects modules and outbox.

use crate::common;

use std::slice::from_ref;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, Setup, hex};
use common::notifications::{a_minute_later, told};
use common::{run_outbox, stories};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{
    AccountDeleted, AccountSuspension, Event, MonthlyChange, MonthlySupportChanged,
    OrganisationKeyChanged, PayoutBankChanged, PayoutFailed, ProfileRemoved, ProjectAnnounced,
    PushKind, PushProvider, PushText, SupportReceived, SupportWentBack, Wake, WakeFuture,
    WebsiteTaken, WebsiteUnproven,
};
use ws_identity::IdentityDirectory;

/// How many followers the list keeps: `ACTIVITY_KEPT` of the module.
const KEPT: usize = 12;

async fn ok(setup: &Setup, device: &Device, method: &str, path: &str) {
    let reply = setup.call(device, method, path).await;
    assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
}

/// `device` comments on `post`, not reviewed yet. Returns the comment's path.
async fn write(setup: &Setup, device: &Device, post: &str, text: &str) -> String {
    let envelope = comment(device, post, text);
    let reply = send(setup, device, &envelope).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{:?}", reply.body);
    format!("/comments/{}", comment_id(&envelope))
}

async fn deliver<E: Event>(setup: &Setup, event: &E) {
    let begun = setup.state.pool().begin().await;
    let mut tx = begun.unwrap_or_else(|err| panic!("{err}"));
    let published = ws_core::publish(&mut tx, event).await;
    published.unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    run_outbox(setup.state.pool()).await;
}

/// Closes the account of `device` as a decision does, or opens it again.
async fn close(setup: &Setup, device: &Device, closed: bool) {
    let mut conn = setup.state.pool().acquire().await;
    let conn = conn.as_mut().unwrap_or_else(|err| panic!("{err}"));
    let identity = IdentityDirectory::new();
    let done = if closed {
        let closing = identity.suspend(conn, &device.account, [7; 16], None).await;
        closing.map(|_| ())
    } else {
        identity.lift(conn, [7; 16]).await
    };
    done.unwrap_or_else(|err| panic!("{err}"));
}

fn on(what: &str, other: &Device) -> String {
    format!("/social/{what}/{}", hex(other.account.as_bytes()))
}

#[sqlx::test(migrations = false)]
async fn a_post_has_one_entry_while_a_comment_the_author_may_read_stands(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (wren, finch) = (setup.device().await, setup.device().await);
    let post = publish(&setup, &quill, "What do you think?").await;
    let first = write(&setup, &moss, &post, "Good.").await;
    review(&setup).await;
    let entry = json!({"kind": "post_commented", "post_id": post});
    let shown = told(&setup, &quill, 0).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, entry);
    assert_eq!(told(&setup, &moss, 0).await, []);

    a_minute_later(&setup).await;
    write(&setup, &quill, &post, "Thank you.").await;
    review(&setup).await;
    assert_eq!(told(&setup, &quill, shown[0].0).await, []);

    write(&setup, &finch, &post, "You again.").await;
    let second = write(&setup, &wren, &post, "Not good.").await;
    review(&setup).await;
    let moved = told(&setup, &quill, shown[0].0).await;
    assert_eq!(moved.len(), 1);
    assert_eq!(told(&setup, &quill, 0).await, moved);

    // The writer's own block leaves the comment public, and the entry does
    // not tell of it.
    ok(&setup, &quill, "PUT", &format!("{second}/hidden")).await;
    close(&setup, &moss, true).await;
    ok(&setup, &finch, "PUT", &on("blocks", &quill)).await;
    assert_eq!(told(&setup, &quill, 0).await, moved);
    ok(&setup, &quill, "PUT", &on("blocks", &finch)).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    close(&setup, &moss, false).await;
    assert_eq!(told(&setup, &quill, 0).await, moved);
    ok(&setup, &moss, "DELETE", &first).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_follow_shows_while_it_stands_and_is_new_once(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let follow = on("following", &quill);
    ok(&setup, &moss, "PUT", &follow).await;
    let shown = told(&setup, &quill, 0).await;
    let about = json!({"kind": "followed", "account": hex(moss.account.as_bytes())});
    assert_eq!(shown, [(1, about)]);
    ok(&setup, &moss, "DELETE", &follow).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    a_minute_later(&setup).await;
    ok(&setup, &moss, "PUT", &follow).await;
    assert_eq!(told(&setup, &quill, 0).await, shown);

    // The follower's account goes, and with it the newest notification.
    deliver(&setup, &AccountDeleted::new(&moss.account)).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    let wren = setup.device().await;
    ok(&setup, &wren, "PUT", &follow).await;
    assert_eq!(told(&setup, &quill, 1).await.len(), 1);
}

/// A push service that counts the pushes it took.
#[derive(Clone, Default)]
pub(crate) struct Pushes(pub(crate) Arc<AtomicUsize>);

impl PushProvider for Pushes {
    fn kind(&self) -> PushKind {
        PushKind::Web
    }

    fn public_key(&self) -> Option<&str> {
        None
    }

    fn accepts(&self, _address: &str) -> bool {
        true
    }

    fn wake<'a>(&'a self, _address: &'a str, _text: PushText) -> WakeFuture<'a> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Ok(Wake::Taken) })
    }
}

#[sqlx::test(migrations = false)]
async fn what_the_list_leaves_out_wakes_nobody(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let pushes = Pushes::default();
    let hub = ws_api::app(
        &ws_app::registry().unwrap_or_else(|err| panic!("{err}")),
        setup.state.clone().with_push_provider(pushes.clone()),
        ws_api::config::Limits::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = setup.device().await;
    for (path, body) in [
        (
            "/notifications/push",
            json!({"kind": "web", "endpoint": "https://push.example/1"}),
        ),
        ("/notifications/push/news", json!({"when": "as_it_happens"})),
    ] {
        let request = setup.signed(&quill, "PUT", path, &body.to_string());
        let reply = common::send(&hub, request).await;
        assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
    }
    // The worker's own state, which has to be able to ask every module.
    let worker =
        ws_app::handler_state(setup.state.pool().clone()).with_push_provider(pushes.clone());
    let follow = on("following", &quill);
    let (moss, wren) = (setup.device().await, setup.device().await);
    ok(&setup, &moss, "PUT", &follow).await;
    run_outbox(setup.state.pool()).await;
    ok(&setup, &quill, "PUT", &on("blocks", &moss)).await;
    assert!(
        ws_notifications::wake_due(&worker, &[PushKind::Web])
            .await
            .is_ok()
    );
    assert_eq!(pushes.0.load(Ordering::Relaxed), 0);
    ok(&setup, &wren, "PUT", &follow).await;
    run_outbox(setup.state.pool()).await;
    assert!(
        ws_notifications::wake_due(&worker, &[PushKind::Web])
            .await
            .is_ok()
    );
    assert_eq!(pushes.0.load(Ordering::Relaxed), 1);
}

/// What takes a mention away, or only out of sight, and whether the hub then
/// forgets the notification.
#[sqlx::test(migrations = false)]
async fn a_mention_is_told_of_and_goes_whenever_the_story_or_the_name_does(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let moss = setup.device().await;
    let mut last = 0;
    for (label, forgotten) in [
        ("the name is taken out", true),
        ("a block begins", true),
        ("the author deletes the story", true),
        ("the story ends", true),
        ("the author's account is deleted", true),
        ("a moderator withholds the story", false),
    ] {
        let quill = setup.device().await;
        let (story, opening) = stories::naming(&quill, setup.now().as_secs(), moss.account);
        let sent = json!({ "mention": opening });
        let published = stories::put_with(&setup, &quill, &story, sent).await;
        assert_eq!(
            published.status,
            StatusCode::CREATED,
            "{:?}",
            published.body
        );
        let id = stories::id(&story);
        let about = json!({"kind": "story_mentioned", "story_id": id,
                           "account": hex(quill.account.as_bytes())});
        let shown = told(&setup, &moss, 0).await;
        assert_eq!(shown.len(), 1, "{label}: {shown:?}");
        assert_eq!(shown[0].1, about, "{label}");
        assert!(shown[0].0 > last, "{label}");
        last = shown[0].0;
        assert_eq!(told(&setup, &quill, 0).await, [], "{label}");

        let run = async |sql: &'static str| {
            let ran = sqlx::query(sql).execute(&pool).await;
            ran.unwrap_or_else(|err| panic!("{err}"));
        };
        match label {
            "the name is taken out" => stories::take_out(&setup, &moss, &story).await,
            "a block begins" => ok(&setup, &quill, "PUT", &on("blocks", &moss)).await,
            "the author deletes the story" => {
                ok(&setup, &quill, "DELETE", &format!("/stories/{id}")).await;
            }
            "the story ends" => {
                run("UPDATE stories.stories SET published_at = published_at - 86400").await;
                assert_eq!(
                    told(&setup, &moss, 0).await,
                    [],
                    "{label}, before the worker"
                );
                let removed = ws_stories::remove_ended_now(&setup.state).await;
                removed.unwrap_or_else(|err| panic!("{err}"));
            }
            "the author's account is deleted" => {
                deliver(&setup, &AccountDeleted::new(&quill.account)).await;
            }
            _ => run("UPDATE stories.stories SET withheld_by = substr(record, 1, 16)").await,
        }
        assert_eq!(told(&setup, &moss, 0).await, [], "{label}");
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM notifications.notifications WHERE kind = 'story_mentioned'",
        )
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(kept == 0, forgotten, "{label}");
    }
}

/// The outbox delivers the end of a mention before its beginning if it comes so.
#[sqlx::test(migrations = false)]
async fn a_name_taken_out_before_anybody_was_told_makes_no_notification(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (story, opening) = stories::naming(&quill, setup.now().as_secs(), moss.account);
    let sent = json!({ "mention": opening });
    let published = stories::put_with(&setup, &quill, &story, sent).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    stories::take_out(&setup, &moss, &story).await;
    run_outbox(setup.state.pool()).await;
    let (_, bundle) = setup.export(&moss).await;
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert!(!bundle.contains("story_mentioned"), "{bundle}");
}

/// `device` creates something with `body` at `path`. Returns its id.
async fn made(setup: &Setup, device: &Device, path: &str, body: Value) -> String {
    let reply = setup
        .send(setup.signed(device, "POST", path, &body.to_string()))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    reply.json()["id"].as_str().unwrap_or_default().to_owned()
}

#[sqlx::test(migrations = false)]
async fn an_invitation_shows_while_it_is_open_and_no_block_stands(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let mut before = 0;
    for (kind, what, role) in [
        ("organisation_invited", "organisation", "editor"),
        ("project_invited", "project", "admin"),
    ] {
        let key = "ab".repeat(16);
        let body = json!({"name": "Press", "creation_key": key});
        let press = made(&setup, &moss, &format!("/{what}s"), body).await;
        let path = format!("/{what}s/{press}/invitations");
        let quills = json!({"account": hex(quill.account.as_bytes()), "role": role});
        let invitation = made(&setup, &moss, &path, quills.clone()).await;
        let shown = told(&setup, &quill, before).await;
        assert_eq!(shown.len(), 1, "{kind}");
        assert_eq!(shown[0].1, json!({"kind": kind, what: press}));
        ok(&setup, &quill, "PUT", &on("blocks", &moss)).await;
        assert_eq!(told(&setup, &quill, before).await, [], "{kind}: blocked");
        ok(&setup, &quill, "DELETE", &on("blocks", &moss)).await;
        assert_eq!(told(&setup, &quill, before).await, shown, "{kind}");
        ok(&setup, &moss, "DELETE", &format!("{path}/{invitation}")).await;
        assert_eq!(told(&setup, &quill, before).await, [], "{kind}: withdrawn");
        // The same one asks again: nothing new.
        made(&setup, &moss, &path, quills).await;
        assert_eq!(told(&setup, &quill, before).await, shown, "{kind}: again");
        before = shown[0].0;
    }
}

/// What the notifications of `device` newer than `seen` say, and the id of the
/// newest, or `seen` if there is none.
async fn said(setup: &Setup, device: &Device, seen: i64) -> (Vec<Value>, i64) {
    let shown = told(setup, device, seen).await;
    let newest = shown.first().map_or(seen, |(id, _)| *id);
    (shown.into_iter().map(|(_, about)| about).collect(), newest)
}

#[sqlx::test(migrations = false)]
async fn a_new_owner_is_told_while_the_project_is_theirs_and_so_are_the_others(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (wren, finch) = (setup.device().await, setup.device().await);
    let body = json!({"name": "Press", "description": "", "creation_key": "ab".repeat(16)});
    let press = made(&setup, &moss, "/projects", body).await;
    let path = format!("/projects/{press}");
    for (member, role) in [(&quill, "admin"), (&wren, "admin"), (&finch, "contributor")] {
        let body = json!({"account": hex(member.account.as_bytes()), "role": role});
        let invitation = made(&setup, &moss, &format!("{path}/invitations"), body).await;
        let accept = format!("{path}/invitations/{invitation}/accept");
        ok(&setup, member, "POST", &accept).await;
        assert_eq!(told(&setup, member, 0).await, []);
    }

    let hand_over = async |from: &Device, to: &Device| {
        let member = format!("{path}/members/{}", hex(to.account.as_bytes()));
        let request = setup.signed(from, "PUT", &member, r#"{"role":"owner"}"#);
        let reply = setup.send(request).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    };
    let about = json!({"kind": "project_owned", "project": press});
    let passed_on = json!({"kind": "project_passed_on", "project": press});
    hand_over(&moss, &quill).await;
    let shown = told(&setup, &quill, 0).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, about);
    // Whoever creates a project is not told, and whoever gets it back is.
    assert_eq!(told(&setup, &moss, 0).await, []);
    let (others, seen) = said(&setup, &finch, 0).await;
    assert_eq!(others, from_ref(&passed_on));
    a_minute_later(&setup).await;
    hand_over(&quill, &moss).await;
    let (others, seen) = said(&setup, &finch, seen).await;
    assert_eq!(others, from_ref(&passed_on));
    assert_eq!(told(&setup, &quill, 0).await, []);
    assert_eq!(told(&setup, &moss, 0).await, [(1, about.clone())]);

    // The owners' accounts go, and the project passes from admin to admin.
    a_minute_later(&setup).await;
    deliver(&setup, &AccountDeleted::new(&moss.account)).await;
    assert_eq!(told(&setup, &quill, 0).await, shown);
    assert_eq!(said(&setup, &finch, seen).await.0, from_ref(&passed_on));
    let told_wren = told(&setup, &wren, 0).await;
    assert_eq!(told_wren.len(), 1);
    assert_eq!(told_wren[0].1, passed_on);
    deliver(&setup, &AccountDeleted::new(&quill.account)).await;
    let told_wren = told(&setup, &wren, 0).await;
    assert_eq!(told_wren.len(), 1);
    assert_eq!(told_wren[0].1, about);

    // The last admin goes, no contributor follows, and the project is archived.
    assert_eq!(said(&setup, &finch, 0).await.0, from_ref(&passed_on));
    deliver(&setup, &AccountDeleted::new(&wren.account)).await;
    let archived = json!({"kind": "project_archived", "project": press});
    assert_eq!(said(&setup, &finch, 0).await.0, [archived, passed_on]);
}

/// The role is the one of now, so an entry stays true after a change that
/// makes none.
#[sqlx::test(migrations = false)]
async fn who_gets_another_role_from_somebody_else_reads_which_one_while_a_member(pool: PgPool) {
    let setup = Setup::start(pool).await;
    for (kind, path, of, roles, own) in [
        (
            "organisation_role_changed",
            "/organisations",
            "organisation",
            ["member", "editor", "admin"],
            "member",
        ),
        (
            "project_role_changed",
            "/projects",
            "project",
            ["admin", "contributor", "admin"],
            "contributor",
        ),
    ] {
        let (owner, member) = (setup.device().await, setup.device().await);
        let body = json!({"name": "Press", "description": "", "creation_key": "ab".repeat(16)});
        let id = made(&setup, &owner, path, body).await;
        let account = hex(member.account.as_bytes());
        let body = json!({"account": account, "role": roles[0]});
        let path = format!("{path}/{id}");
        let invitation = made(&setup, &owner, &format!("{path}/invitations"), body).await;
        let accept = format!("{path}/invitations/{invitation}/accept");
        ok(&setup, &member, "POST", &accept).await;
        let set = async |by: &Device, role: &str| {
            let body = json!({"role": role}).to_string();
            let request = setup.signed(by, "PUT", &format!("{path}/members/{account}"), &body);
            let reply = setup.send(request).await;
            assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        };
        let about = |role: &str| json!({"kind": kind, of: id, "role": role});
        set(&owner, roles[1]).await;
        let (first, seen) = said(&setup, &member, 0).await;
        assert_eq!(first, [about(roles[1])]);
        a_minute_later(&setup).await;
        set(&owner, roles[2]).await;
        let (second, seen) = said(&setup, &member, seen).await;
        assert_eq!(second, [about(roles[2])]);
        a_minute_later(&setup).await;
        set(&member, own).await;
        assert_eq!(said(&setup, &member, seen).await.0, [] as [Value; 0]);
        assert_eq!(said(&setup, &member, 0).await.0, [about(own)]);
        ok(&setup, &member, "POST", &format!("{path}/leave")).await;
        assert_eq!(told(&setup, &member, 0).await, [], "{kind}");
        assert_eq!(told(&setup, &owner, 0).await, [], "{kind}");
    }
}

#[sqlx::test(migrations = false)]
async fn the_others_are_told_what_the_owner_ends(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (owner, admin) = (setup.device().await, setup.device().await);
    let account = hex(admin.account.as_bytes());
    let mut paths = Vec::new();
    for path in ["/projects", "/organisations"] {
        let body = json!({"name": "Press", "description": "", "creation_key": "ab".repeat(16)});
        let path = format!("{path}/{}", made(&setup, &owner, path, body).await);
        let body = json!({"account": account, "role": "admin"});
        let invitation = made(&setup, &owner, &format!("{path}/invitations"), body).await;
        let accept = format!("{path}/invitations/{invitation}/accept");
        ok(&setup, &admin, "POST", &accept).await;
        paths.push(path);
    }
    for _ in 0..2 {
        ok(&setup, &owner, "POST", &format!("{}/archive", paths[0])).await;
    }
    let project = paths[0].trim_start_matches("/projects/");
    let archived = json!({"kind": "project_archived", "project": project});
    assert_eq!(said(&setup, &admin, 0).await.0, from_ref(&archived));
    assert_eq!(told(&setup, &owner, 0).await, []);

    // The owner's account goes, and the admin follows in the organisation. In an
    // archived project nobody does.
    deliver(&setup, &AccountDeleted::new(&owner.account)).await;
    let organisation = paths[1].trim_start_matches("/organisations/");
    let owns = json!({"kind": "organisation_role_changed", "organisation": organisation,
                      "role": "owner"});
    assert_eq!(said(&setup, &admin, 0).await.0, [owns, archived]);
}

/// `setup` publishes no project yet, so the test writes what the projects
/// module does when an owner announces one.
#[sqlx::test(migrations = false)]
async fn a_member_is_told_that_the_project_goes_public_while_it_does(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let body = json!({"name": "Press", "description": "", "creation_key": "ab".repeat(16)});
    let project = made(&setup, &moss, "/projects", body).await;
    let path = format!("/projects/{project}");
    let account = hex(quill.account.as_bytes());
    let body = json!({"account": account, "role": "contributor"});
    let invitation = made(&setup, &moss, &format!("{path}/invitations"), body).await;
    let accept = format!("{path}/invitations/{invitation}/accept");
    ok(&setup, &quill, "POST", &accept).await;

    let set = "UPDATE projects.projects SET public_at = to_timestamp(4000000000)";
    let about = json!({"kind": "project_announced", "project": project.clone(),
                       "public_at": 4_000_000_000_i64});
    let announced = ProjectAnnounced { project, account };
    let mut seen = 0;
    // A second announcement is new, although the first was read.
    for _ in 0..2 {
        sqlx::query(set)
            .execute(setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        deliver(&setup, &announced).await;
        // None pushes another out, also not those that were called off.
        if seen == 0 {
            for n in 0..=KEPT {
                let project = format!("{n:032x}");
                let account = announced.account.clone();
                deliver(&setup, &ProjectAnnounced { project, account }).await;
            }
        }
        let shown = told(&setup, &quill, seen).await;
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].1, about);
        seen = shown[0].0;
        ok(&setup, &moss, "DELETE", &format!("{path}/publication")).await;
        assert_eq!(told(&setup, &quill, 0).await, []);
        a_minute_later(&setup).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_flood_of_followers_keeps_a_decision_on_the_first_page(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let removal = ProfileRemoved {
        case_id: "0c".repeat(16),
        account: hex(quill.account.as_bytes()),
    };
    deliver(&setup, &removal).await;
    let decision = told(&setup, &quill, 0).await;
    assert_eq!(decision.len(), 1);

    for _ in 0..=KEPT {
        let follower = setup.device().await;
        ok(&setup, &follower, "PUT", &on("following", &quill)).await;
    }
    let shown = told(&setup, &quill, 0).await;
    assert_eq!(shown.len(), KEPT + 1);
    assert_eq!(shown.last(), decision.last());
}

#[sqlx::test(migrations = false)]
async fn a_recipient_is_told_of_each_support_once_and_of_a_returned_payout(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    for payment in ["01", "02", "01"] {
        let received = SupportReceived {
            payment: payment.repeat(16),
            recipient: hex(quill.account.as_bytes()),
        };
        deliver(&setup, &received).await;
    }
    let about = |id: &str| json!({"kind": "support_received", "payment": id.repeat(16)});
    let shown = told(&setup, &quill, 0).await;
    let shown: Vec<_> = shown.into_iter().map(|(_, about)| about).collect();
    assert_eq!(shown, [about("02"), about("01")]);
    assert_eq!(told(&setup, &moss, 0).await, []);
    let failed = PayoutFailed {
        payout: "03".repeat(16),
        recipient: hex(quill.account.as_bytes()),
    };
    deliver(&setup, &failed).await;
    let newest = told(&setup, &quill, 0).await.remove(0).1;
    let expected = json!({"kind": "payout_failed", "payout": "03".repeat(16)});
    assert_eq!(newest, expected);
    let changed = PayoutBankChanged {
        since: 0,
        recipient: hex(quill.account.as_bytes()),
        opens_at: 0,
    };
    deliver(&setup, &changed).await;
    let newest = told(&setup, &quill, 0).await.remove(0).1;
    assert_eq!(newest, json!({"kind": "payout_bank_changed"}));
}

#[sqlx::test(migrations = false)]
async fn a_giver_and_a_recipient_are_told_that_money_went_back(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    for is_giver in [true, false] {
        let went_back = SupportWentBack {
            payment: "01".repeat(16),
            account: hex(quill.account.as_bytes()),
            is_giver,
        };
        deliver(&setup, &went_back).await;
    }
    let shown = told(&setup, &quill, 0).await;
    let shown: Vec<_> = shown.into_iter().map(|(_, about)| about).collect();
    let about = |kind: &str| json!({"kind": kind, "payment": "01".repeat(16)});
    let kinds = ["support_taken_back", "support_given_back"];
    assert_eq!(shown, kinds.map(about));
}

#[sqlx::test(migrations = false)]
async fn an_owner_is_told_of_a_website_without_its_code_or_with_that_of_another(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    for ended in [false, true] {
        let unproven = WebsiteUnproven {
            organisation: "01".repeat(16),
            account: hex(quill.account.as_bytes()),
            ended,
        };
        deliver(&setup, &unproven).await;
    }
    let taken = WebsiteTaken {
        organisation: "01".repeat(16),
        account: hex(quill.account.as_bytes()),
    };
    deliver(&setup, &taken).await;
    let shown = told(&setup, &quill, 0).await;
    let shown: Vec<_> = shown.into_iter().map(|(_, about)| about).collect();
    let about = |kind: &str| json!({"kind": kind, "organisation": "01".repeat(16)});
    let kinds = ["website_taken", "verification_ended", "website_unproven"];
    assert_eq!(shown, kinds.map(about));
}

#[sqlx::test(migrations = false)]
async fn whoever_leads_an_organisation_is_told_each_time_its_root_key_changes(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let mut newest = 0;
    for replaced in [false, true] {
        let changed = OrganisationKeyChanged {
            organisation: "01".repeat(16),
            account: hex(quill.account.as_bytes()),
            replaced,
        };
        deliver(&setup, &changed).await;
        let shown = told(&setup, &quill, newest).await;
        let kinds = ["organisation_key_changed", "organisation_key_replaced"];
        let about = json!({"kind": kinds[usize::from(replaced)], "organisation": "01".repeat(16)});
        assert_eq!(
            shown.iter().map(|(_, about)| about).collect::<Vec<_>>(),
            [&about]
        );
        newest = shown[0].0;
    }
}

#[sqlx::test(migrations = false)]
async fn a_giver_is_told_of_what_changes_about_a_monthly_support(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    for change in [
        MonthlyChange::Terms,
        MonthlyChange::Commission,
        MonthlyChange::ChargeFailed,
        MonthlyChange::Ended,
    ] {
        let changed = MonthlySupportChanged {
            support: "01".repeat(16),
            giver: hex(quill.account.as_bytes()),
            change,
        };
        deliver(&setup, &changed).await;
    }
    let shown = told(&setup, &quill, 0).await;
    let shown: Vec<_> = shown.into_iter().map(|(_, about)| about).collect();
    let about = |kind: &str| json!({"kind": kind, "support": "01".repeat(16)});
    let kinds = [
        "monthly_ended",
        "monthly_charge_failed",
        "monthly_commission_changed",
        "monthly_terms_changed",
    ];
    assert_eq!(shown, kinds.map(about));
}
