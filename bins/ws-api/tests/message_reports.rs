//! Reported messages with the real messaging, moderation, staff and identity
//! modules, and the check of the hub's tag that the hub binary holds.

use crate::common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, hex, request};
use common::hub::franking_keys;
use common::reports::{Site, id, removal, removed, reversed, text};
use common::staff::staff_reply;
use common::storage::{PROVIDER, TempDir, upload};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::MessageTagger;
use ws_crypto::SymmetricKey;
use ws_protocol::message::{
    Attachment, MessageId, MessageRef, ReplyTo, encode_attachment, encode_text, frank,
    seal_attachment,
};
use ws_protocol::{ContentId, KeyId, MediaType, ProviderId, TaggedFields, UnixTime};

const GROUP: [u8; 32] = [0x77; 32];

/// A message as its receiver kept it: `plaintext` that `sender` sent to
/// `GROUP` at `at`, with the tag that the hub gave it then.
fn kept(sender: &Device, plaintext: &[u8], at: u64) -> Value {
    let opening_key = [0xa1; 32];
    let (commitment, _) = frank(plaintext, &SymmetricKey::from_random_bytes(&opening_key));
    let device = [0xb2; 32];
    let fields = TaggedFields {
        sender: sender.account,
        sender_device: KeyId::from_bytes(device),
        group_id: GROUP,
        epoch: 4,
        received_at: UnixTime::from_secs(at),
    };
    json!({"device": hex(&device), "epoch": 4, "received_at": at,
           "tag": hex(&franking_keys().tag(&fields, &commitment)),
           "opening_key": hex(&opening_key), "plaintext": URL_SAFE_NO_PAD.encode(plaintext)})
}

fn plaintext(number: u8, text: &str, replies_to: Option<ReplyTo>) -> Vec<u8> {
    encode_text(MessageId::from_bytes([number; 16]), text, replies_to)
        .unwrap_or_else(|err| panic!("{err:?}"))
}

/// `file` as a message names it, and its sealed bytes.
fn sealed(file: &[u8], media_type: MediaType) -> (Attachment, Vec<u8>) {
    let (key, sealed) = seal_attachment(file).unwrap_or_else(|err| panic!("{err}"));
    let size = u64::try_from(file.len()).unwrap_or(0);
    let at = vec![ProviderId::from_bytes(PROVIDER)];
    let attachment = Attachment::new(ContentId::of(&sealed), key, size, media_type, at);
    (attachment.unwrap_or_else(|err| panic!("{err}")), sealed)
}

fn with_attachment(number: u8, attachment: &Attachment, caption: &str) -> Vec<u8> {
    encode_attachment(MessageId::from_bytes([number; 16]), attachment, caption)
        .unwrap_or_else(|err| panic!("{err:?}"))
}

fn message(sender: &Device, number: u8, text: &str, at: u64) -> Value {
    kept(sender, &plaintext(number, text, None), at)
}

/// What a report of `messages` of `sender` in `GROUP` names.
fn named(sender: &Device, messages: Vec<Value>) -> Value {
    json!({"account": id(sender), "group_id": hex(&GROUP), "messages": messages})
}

/// A warning for the messages at `places` of the case.
fn warned(places: &[i16]) -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("warned");
    decision["messages"] = json!(places);
    decision
}

impl Site {
    /// Puts the owner and the reporter into a direct chat.
    async fn chat(&self) {
        let two = [&self.owner, &self.reporter].map(|one| one.account.as_bytes().to_vec());
        sqlx::query(
            "INSERT INTO messaging.groups (group_id, epoch, direct, state) VALUES ($1, 5, $2, '')",
        )
        .bind(&GROUP[..])
        .bind(&two[..])
        .execute(self.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn messages_case(&self, messages: Vec<Value>) -> String {
        let content = json!({"kind": "messages", "author": id(&self.owner)});
        self.case_of(named(&self.owner, messages), content).await
    }

    /// Puts the owner, the reporter and `third` into a group.
    async fn group(&self, third: &Device) {
        sqlx::query("INSERT INTO messaging.groups (group_id, epoch, state) VALUES ($1, 5, '')")
            .bind(&GROUP[..])
            .execute(self.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        for one in [&self.owner, &self.reporter, third] {
            self.joins_messages(one).await;
        }
    }

    async fn joins_messages(&self, one: &Device) {
        sqlx::query(
            "INSERT INTO messaging.members (group_id, device_key_id, account)
             VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        )
        .bind(&GROUP[..])
        .bind(&KeyId::of(one.key.verifying_key()).as_bytes()[..])
        .bind(&one.account.as_bytes()[..])
        .execute(self.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Uploads `photo` sealed for the chat, as an app does before it sends it.
    async fn attach(&self, by: &Device, photo: &[u8]) -> Attachment {
        self.joins_messages(by).await;
        let (attachment, bytes) = sealed(photo, MediaType::Png);
        let object = attachment.object().to_text();
        let body = json!({"group_id": hex(&GROUP), "content_id": object, "size": bytes.len()});
        let granted = self.send(by, "POST", "/media/attachments", &body).await;
        assert_eq!(granted.status, StatusCode::OK, "{:?}", granted.body);
        upload(&self.setup, &text(&granted.json()["grant"]), &bytes).await;
        attachment
    }

    /// The photo of the message `number` of the case, as a moderator gets it.
    async fn photo(&self, case_id: &str, number: u8) -> Option<Vec<u8>> {
        let message = hex(&[number; 16]);
        let path = format!("/moderation/cases/{case_id}/messages/{message}/photo");
        let by = (&self.moderator, self.moderator_id.as_str());
        let reply = staff_reply(&self.setup, by, "GET", &path, None).await;
        if reply.status != StatusCode::OK {
            let refused = reply.assert_problem(StatusCode::NOT_FOUND);
            assert_eq!(refused["code"], "image_not_found");
            return None;
        }
        assert_eq!(reply.header("x-content-type-options"), "nosniff");
        Some(reply.body.to_vec())
    }

    /// Whether the hub's storage serves the sealed bytes.
    async fn is_served(&self, attachment: &Attachment) -> bool {
        let id = attachment.object().to_text();
        let object = common::get(&format!("/hosted-storage/v1/objects/{id}"));
        self.setup.send(object).await.status == StatusCode::OK
    }

    /// The member that the hub refuses the decision for.
    async fn refused(&self, case_id: &str, decision: Value) -> Value {
        let path = format!("/moderation/cases/{case_id}/decision");
        let (status, answer) = self.try_staff("POST", &path, Some(decision)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        answer["pointer"].clone()
    }

    /// The owner's statements about messages.
    async fn warnings(&self) -> Value {
        self.own(&self.owner, "/moderation/statements").await["message_statements"].take()
    }

    async fn read_message_case(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/messages");
        self.staff("GET", &path, None).await
    }

    /// Every row that the module holds of messages, cases and reports.
    async fn stored(&self) -> String {
        sqlx::query_scalar(
            "SELECT concat((SELECT string_agg(m::text, ' ') FROM moderation.messages m),
                           (SELECT string_agg(c::text, ' ') FROM moderation.cases c),
                           (SELECT string_agg(r::text, ' ') FROM moderation.reports r))",
        )
        .fetch_one(self.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// How many messages the hub holds for all cases together.
    async fn messages_left(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM moderation.messages")
            .fetch_one(self.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The one report of messages that is decided, as its reporter reads it.
    async fn decided(&self) -> Value {
        let mut read = self.own(&self.reporter, "/moderation/reports").await;
        let mut reports = read["message_reports"].take();
        let mut all = reports.as_array_mut().into_iter().flatten();
        let decided = all.find(|report| !report["decision"].is_null());
        decided.map_or(Value::Null, Value::take)
    }
}

#[sqlx::test(migrations = false)]
async fn a_moderator_reads_what_the_tags_prove_and_the_hub_keeps_no_more(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    // The reporter's client can give its message the id of the first one here.
    let to = |sender: &Device| {
        ReplyTo::Message(MessageRef {
            id: MessageId::from_bytes([1; 16]),
            sender: sender.account,
        })
    };
    let answer = plaintext(2, "Yes, I want that.", Some(to(&site.reporter)));
    let later = kept(&site.owner, &answer, 1_767_225_060);
    let last = plaintext(3, "I know where you live.", Some(to(&site.owner)));
    let last = kept(&site.owner, &last, 1_767_225_120);
    let first = message(&site.owner, 1, "Look outside.", 1_767_225_000);
    let story = ReplyTo::Story(ContentId::of(b"a story"));
    let story = plaintext(4, "You look good there.", Some(story));
    let story = kept(&site.owner, &story, 1_767_225_180);
    let all = vec![story, last, later, first.clone()];
    let case_id = site.messages_case(all.clone()).await;
    assert_eq!(
        site.read_message_case(&case_id).await,
        json!({"account": id(&site.owner), "messages": [
            {"message_id": "01".repeat(16), "received_at": 1_767_225_000,
             "replies_to": null, "replies_to_other": false, "replies_to_story": false,
             "text": "Look outside."},
            {"message_id": "02".repeat(16), "received_at": 1_767_225_060,
             "replies_to": null, "replies_to_other": true, "replies_to_story": false,
             "text": "Yes, I want that."},
            {"message_id": "03".repeat(16), "received_at": 1_767_225_120,
             "replies_to": "01".repeat(16), "replies_to_other": false, "replies_to_story": false,
             "text": "I know where you live."},
            {"message_id": "04".repeat(16), "received_at": 1_767_225_180,
             "replies_to": null, "replies_to_other": false, "replies_to_story": true,
             "text": "You look good there."},
        ]})
    );

    // The same messages are the same case, others are another one.
    let again = named(&site.owner, all.into_iter().rev().collect());
    let again = site.report_of(&site.reporter, again).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    assert_ne!(site.messages_case(vec![first.clone()]).await, case_id);

    // Nothing of the evidence and the conversation stays.
    let stored = site.stored().await;
    assert!(stored.contains("I know where you live."), "{stored}");
    for gone in [
        hex(&GROUP),
        text(&first["tag"]),
        text(&first["opening_key"]),
    ] {
        assert!(!stored.contains(&gone), "{gone} in {stored}");
    }

    // The reporter reads the decision.
    let decision = json!({"outcome": "no_action", "explanation": "It is a joke between friends."});
    site.decide(&case_id, decision).await;
    let decided = site.decided().await;
    assert_eq!(decided["account"], json!(id(&site.owner)));
    assert_eq!(decided["decision"]["outcome"], "no_action");
}

#[sqlx::test(migrations = false)]
async fn a_case_from_a_group_names_the_reported_account_and_no_other_member(pool: PgPool) {
    let site = Site::start(pool).await;
    let third = site.setup.device().await;
    site.group(&third).await;
    let to_third = MessageRef {
        id: MessageId::from_bytes([1; 16]),
        sender: third.account,
    };
    let answer = plaintext(2, "Yes, all of them.", Some(ReplyTo::Message(to_third)));
    let case_id = site
        .messages_case(vec![kept(&site.owner, &answer, 1_767_225_060)])
        .await;
    let read = site.read_message_case(&case_id).await;
    assert_eq!(read["account"], json!(id(&site.owner)));
    assert_eq!(read["messages"][0]["replies_to_other"], json!(true));

    let case = format!("/moderation/cases/{case_id}");
    let case = site.staff("GET", &case, None).await;
    let shown = format!("{read} {case}");
    let stored = site.stored().await;
    assert!(stored.contains(&id(&site.owner)), "{stored}");
    assert!(!shown.contains(&id(&site.reporter)), "{shown}");
    for everywhere in [shown, stored] {
        assert!(!everywhere.contains(&id(&third)), "{everywhere}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_report_with_one_message_the_hub_cannot_prove_stores_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    let (owner, reporter) = (&site.owner, &site.reporter);
    let stranger = site.setup.device().await;
    let good = message(owner, 1, "Look outside.", 1_767_225_000);
    let changed = |key: &str, value: Value| {
        let mut second = message(owner, 2, "Look outside again.", 1_767_225_001);
        second[key] = value;
        named(owner, vec![good.clone(), second])
    };
    let words = URL_SAFE_NO_PAD.encode(plaintext(2, "Look out again.", None));
    // The same plaintext with the type of a message this version cannot show.
    let mut unknown = plaintext(2, "Look outside again.", None);
    unknown[17] = 0x7e;
    let video = with_attachment(2, &sealed(b"a video", MediaType::Mp4).0, "");
    let many = |count: u8| (1..=count).map(|n| message(owner, n, "Moss.", 1_767_225_000));
    let mut elsewhere = named(owner, vec![good.clone()]);
    elsewhere["group_id"] = json!("66".repeat(32));
    let mut no_group = named(owner, vec![good.clone()]);
    no_group["group_id"] = Value::Null;
    let place = Some("/messages/1");
    let own = named(
        reporter,
        vec![message(reporter, 1, "Go away.", 1_767_225_000)],
    );
    for (why, by, report, status, pointer) in [
        (
            "other words",
            reporter,
            changed("plaintext", json!(words)),
            422,
            place,
        ),
        (
            "another time",
            reporter,
            changed("received_at", json!(1_767_225_002)),
            422,
            place,
        ),
        (
            "another device",
            reporter,
            changed("device", json!("b3".repeat(32))),
            422,
            place,
        ),
        (
            "another epoch",
            reporter,
            changed("epoch", json!(5)),
            422,
            place,
        ),
        (
            "another author",
            reporter,
            named(&stranger, vec![good.clone()]),
            422,
            Some("/messages/0"),
        ),
        ("another conversation", reporter, elsewhere, 404, None),
        (
            "no text",
            reporter,
            named(
                owner,
                vec![good.clone(), kept(owner, &unknown, 1_767_225_001)],
            ),
            422,
            place,
        ),
        (
            "a video",
            reporter,
            named(
                owner,
                vec![good.clone(), kept(owner, &video, 1_767_225_001)],
            ),
            422,
            place,
        ),
        (
            "one twice",
            reporter,
            named(owner, vec![good.clone(), good.clone()]),
            422,
            place,
        ),
        (
            "none",
            reporter,
            named(owner, Vec::new()),
            422,
            Some("/messages"),
        ),
        (
            "too many",
            reporter,
            named(owner, many(21).collect()),
            422,
            Some("/messages"),
        ),
        ("one's own", reporter, own, 422, Some("/account")),
        (
            "not a member",
            &stranger,
            named(owner, vec![good.clone()]),
            404,
            None,
        ),
        // Or whoever a member passed a message on to would learn that it is
        // genuine.
        (
            "not a member, of a false one",
            &stranger,
            changed("plaintext", json!(words)),
            404,
            None,
        ),
        ("no conversation", reporter, no_group, 400, None),
    ] {
        let reply = site.report_of(by, report).await;
        let answer = reply.json();
        assert_eq!(reply.status.as_u16(), status, "{why}: {answer}");
        assert_eq!(answer["pointer"].as_str(), pointer, "{why}: {answer}");
    }

    // Without an account nobody is a member.
    let mut open = named(owner, vec![good.clone()]);
    for (key, value) in [
        ("category", "harassment"),
        ("ground", "guideline"),
        ("explanation", "It mocks my brother."),
    ] {
        open[key] = json!(value);
    }
    open["request_id"] = json!("5e".repeat(32));
    let open = request("POST", "/moderation/open-reports", open.to_string(), None);
    let reply = site.setup.send(open).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{:?}", reply.body);
    let cases = site.staff("GET", "/moderation/cases", None).await;
    assert_eq!(cases["cases"], json!([]));

    // Twenty are not too many. A device in the conversation makes a member,
    // and once everybody left, the conversation is gone.
    let twenty = named(owner, many(20).collect());
    sqlx::query(
        "INSERT INTO messaging.members (group_id, device_key_id, account) VALUES ($1, $1, $2)",
    )
    .bind(&GROUP[..])
    .bind(&stranger.account.as_bytes()[..])
    .execute(site.setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    for by in [reporter, &stranger] {
        let reply = site.report_of(by, twenty.clone()).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    }
    sqlx::query("DELETE FROM messaging.groups")
        .execute(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = site.report_of(reporter, twenty).await;
    let answer = reply.json();
    assert_eq!(answer["code"], "conversation_not_found", "{answer}");
}

#[sqlx::test(migrations = false)]
async fn reported_messages_stay_as_long_as_a_decision_needs_them(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    let one = |number| vec![message(&site.owner, number, "Look outside.", 1_767_225_000)];
    let case_id = site.messages_case(one(1)).await;
    let open = site.messages_case(one(2)).await;
    // Its author learns nothing of it, or they would know who reported.
    let bundle = site.export(&site.owner).await;
    assert!(
        !bundle.contains(&case_id) && !bundle.contains("Look outside."),
        "{bundle}"
    );
    let bundle = site.export(&site.reporter).await;
    assert!(
        bundle.contains(&format!(r#""messages_of":"{}""#, id(&site.owner))),
        "{bundle}"
    );

    let decision = json!({"outcome": "no_action", "explanation": "It is a joke between friends."});
    site.decide(&case_id, decision).await;
    let held = async |case_id: &str| {
        let read = site.read_message_case(case_id).await;
        read["messages"].as_array().map_or(0, Vec::len)
    };
    let mut complaint = String::new();
    for (days, step, count) in [(183, "", 1), (184, "complain", 1), (184, "answer", 0)] {
        if step == "complain" {
            let of = json!({"report_id": site.decided().await["report_id"]});
            complaint = site.contest(&site.reporter, of).await;
        } else if step == "answer" {
            let answer = json!({"outcome": "upheld", "reasons": "It is a joke."});
            site.staff("POST", &complaint, Some(answer)).await;
        }
        sqlx::query(
            "UPDATE moderation.decisions
             SET decided_at = floor(extract(epoch FROM now()))::bigint - $1 * 86400",
        )
        .bind(days)
        .execute(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            ws_moderation::clear_contacts_now(&site.setup.state).await,
            Ok(0)
        );
        assert_eq!(held(&case_id).await, count, "{days} days, {step}");
    }

    // An open case outlives its reporter, but not the account it is about.
    site.delete_account(&site.reporter).await;
    site.run_outbox().await;
    assert_eq!(held(&open).await, 1);
    site.delete_account(&site.owner).await;
    assert_eq!(held(&open).await, 0);
    site.run_outbox().await;
    let gone = json!({"account": null, "messages": []});
    assert_eq!(site.read_message_case(&open).await, gone);
    assert_eq!(site.refused(&open, warned(&[0])).await, "/messages");
    assert_eq!(site.messages_left().await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_warned_person_reads_the_messages_at_fault_and_nothing_else_of_the_report(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    let texts = ["Hello there.", "Look outside.", "I know where you live."];
    let messages = (1..).zip(texts).map(|(number, text)| {
        let at = 1_767_225_000 + u64::from(number);
        message(&site.owner, number, text, at)
    });
    let case_id = site.messages_case(messages.collect()).await;
    let profile = json!({"handle": "quill.fern", "display_name": "Quill Fern"});
    site.send(&site.owner, "PUT", "/profiles/me", &profile)
        .await;
    let other = json!({"kind": "profile", "author": id(&site.owner)});
    let other = site
        .case_of(json!({"account": id(&site.owner)}), other)
        .await;

    for (case_id, decision, pointer) in [
        (&case_id, removed(), "/outcome"),
        (&other, warned(&[0]), "/outcome"),
        (&case_id, warned(&[]), "/messages"),
        (&case_id, warned(&[2, 3]), "/messages"),
    ] {
        assert_eq!(site.refused(case_id, decision).await, pointer);
    }
    let decided = site.decide(&case_id, warned(&[2])).await;
    assert_eq!(decided["messages"], json!([2]));
    assert_eq!(decided["withheld"], false);

    let warnings = site.warnings().await;
    let warning = &warnings[0];
    assert_eq!(
        (
            &warning["outcome"],
            &warning["started_by"],
            &warning["messages"]
        ),
        (
            &json!("warned"),
            &json!("report"),
            &json!([{"received_at": 1_767_225_003, "text": "I know where you live.",
                     "photo": false}])
        )
    );
    site.run_outbox().await;
    let told = site.own(&site.owner, "/notifications/mine").await;
    let about = json!({"kind": "messages_warned", "case_id": case_id});
    assert_eq!(told["notifications"][0]["about"], about);
    let bundle = site.export(&site.owner).await;
    assert!(bundle.contains("I know where you live."), "{bundle}");
    assert!(!bundle.contains("Look outside."), "{bundle}");
    let read = format!("{warnings} {told}");
    for hidden in [
        "Look outside.",
        "It mocks my brother.",
        &id(&site.reporter),
        &hex(&GROUP),
    ] {
        assert!(!read.contains(hidden), "{hidden} in {read}");
    }

    // The reporter reads that and why, and not what the moderator chose.
    let decided = site.decided().await;
    assert_eq!(decided["decision"]["outcome"], "warned");
    assert_eq!(decided["decision"]["ground"], "guideline");
    assert!(!decided.to_string().contains("where you live"), "{decided}");

    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert!(site.warnings().await[0]["reversed_at"].is_i64());
}

#[sqlx::test(migrations = false)]
async fn a_reversed_decision_of_no_action_warns_the_author_of_the_messages(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    let one = |number, text| message(&site.owner, number, text, 1_767_225_000);
    let threat = || vec![one(1, "Look outside."), one(2, "Good night.")];
    let case_id = site.messages_case(threat()).await;
    let decision = json!({"outcome": "no_action", "explanation": "It is a joke between friends."});
    site.decide(&case_id, decision).await;
    assert_eq!(site.warnings().await, Value::Null);
    let of = json!({"report_id": site.decided().await["report_id"]});
    let path = site.contest(&site.reporter, of).await;

    let mut warning = removal();
    let answer = Some(reversed(Some(warning.clone())));
    let (_, refused) = site.try_staff("POST", &path, answer).await;
    assert_eq!(refused["pointer"], "/removal/messages", "{refused}");
    warning["messages"] = json!([0]);
    let answer = || Some(reversed(Some(warning.clone())));
    // Not while another case warns for the same messages.
    let again = site.messages_case(threat()).await;
    site.decide(&again, warned(&[0])).await;
    let (_, refused) = site.try_staff("POST", &path, answer()).await;
    assert_eq!(refused["code"], "reversal_not_built", "{refused}");
    site.reverse(&site.owner, json!({"case_id": again}), None)
        .await;
    // An open case about them holds those of one second in another order.
    let turned = threat().into_iter().rev().collect();
    let open = site.messages_case(turned).await;
    site.staff("POST", &path, answer()).await;

    let warnings = site.warnings().await;
    let mut stands = warnings.as_array().into_iter().flatten();
    let stands = stands.find(|warning| warning["reversed_at"].is_null());
    let stands = stands.unwrap_or_else(|| panic!("{warnings}"));
    assert_eq!(stands["messages"][0]["text"], "Look outside.");
    assert_eq!(stands["case_id"], json!(open));
    let read = site.own(&site.reporter, "/moderation/reports").await;
    let mut reports = read["message_reports"].as_array().into_iter().flatten();
    let replaced = reports.find_map(|report| report["decision"]["replaced_by"]["outcome"].as_str());
    assert_eq!(replaced, Some("warned"), "{read}");
}

#[sqlx::test(migrations = false)]
async fn a_reversal_keeps_no_message_of_an_author_who_is_deleted(pool: PgPool) {
    let site = Site::start(pool).await;
    site.chat().await;
    let threat = vec![message(&site.owner, 1, "Look outside.", 1_767_225_000)];
    let case_id = site.messages_case(threat).await;
    let decision = json!({"outcome": "no_action", "explanation": "It is a joke between friends."});
    site.decide(&case_id, decision).await;
    let of = json!({"report_id": site.decided().await["report_id"]});
    let path = site.contest(&site.reporter, of).await;

    // The deletion stands, and its erasure has not run yet.
    site.delete_account(&site.owner).await;
    let mut warning = removal();
    warning["messages"] = json!([0]);
    let answer = Some(reversed(Some(warning)));
    let (_, refused) = site.try_staff("POST", &path, answer).await;
    assert_eq!(refused["pointer"], "/removal/messages", "{refused}");
    site.run_outbox().await;
    assert_eq!(site.messages_left().await, 0);
}

#[sqlx::test(migrations = false)]
async fn two_warnings_suspend_for_a_message_sent_after_them(pool: PgPool) {
    const DAY: u64 = 86_400;
    let site = Site::start(pool).await;
    site.chat().await;
    let now = site.setup.now().as_secs();
    let sent = |number, days| message(&site.owner, number, "Look outside.", now - days * DAY);
    for (number, days) in [(1, 9), (2, 6)] {
        let case_id = site.messages_case(vec![sent(number, days)]).await;
        site.decide(&case_id, warned(&[0])).await;
        // Decided two days after the message.
        let decided =
            "UPDATE moderation.decisions SET decided_at = $2 WHERE encode(case_id, 'hex') = $1";
        let opened = "UPDATE moderation.cases SET opened_at = $2 WHERE encode(case_id, 'hex') = $1";
        for past in [decided, opened] {
            sqlx::query(past)
                .bind(&case_id)
                .bind(i64::try_from(now - (days - 2) * DAY).unwrap_or(0))
                .execute(site.setup.state.pool())
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }
    // One from before the second warning, one from after it.
    let case_id = site.messages_case(vec![sent(3, 5), sent(4, 1)]).await;
    let suspending = |place| {
        let mut decision = warned(&[place]);
        decision["suspend_until"] = json!(now + 7 * DAY);
        decision
    };
    let path = format!("/moderation/cases/{case_id}/decision");
    let (_, refused) = site.try_staff("POST", &path, Some(suspending(0))).await;
    assert_eq!(refused["code"], "no_repeated_breaches", "{refused}");
    let decided = site.decide(&case_id, suspending(1)).await;
    assert_eq!(decided["counted_removals"], 2);
    assert_eq!(site.warnings().await[0]["suspended_until"], now + 7 * DAY);
}

/// Waits until the sweep left `count` files in the hub's storage.
async fn left(dir: &TempDir, count: usize) {
    let files = || std::fs::read_dir(dir.0.join("objects")).map_or(0, Iterator::count);
    let deadline = Instant::now() + Duration::from_secs(60);
    while files() != count {
        assert!(Instant::now() < deadline, "{} files, not {count}", files());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_reported_photo_stays_for_moderators_alone_while_its_case_needs_it(pool: PgPool) {
    let (site, _hosted, dir) = Site::start_hosted(&pool).await;
    site.chat().await;
    let owner = &site.owner;
    let file = common::images::png(1000, 1);
    let photo = site.attach(owner, &file).await;
    let foreign = site.attach(&site.reporter, b"of the reporter").await;
    let report = vec![
        kept(owner, &with_attachment(1, &photo, ""), 1_767_225_000),
        // A changed app names the bytes of somebody else.
        kept(owner, &with_attachment(2, &foreign, "Look."), 1_767_225_001),
    ];
    let case_id = site.messages_case(report).await;
    let read = site.read_message_case(&case_id).await;
    let shown = |place: usize| {
        (
            &read["messages"][place]["text"],
            &read["messages"][place]["photo"],
        )
    };
    assert_eq!(shown(0), (&json!(""), &json!("image/png")));
    assert_eq!(shown(1), (&json!("Look."), &json!("image/png")));
    assert_eq!(site.photo(&case_id, 1).await.as_ref(), Some(&file));
    assert_eq!(site.photo(&case_id, 2).await, None);

    // Both are taken back, and their leases end.
    for (by, attachment) in [(owner, &photo), (&site.reporter, &foreign)] {
        let path = format!("/media/attachments/{}", attachment.object().to_text());
        let ended = site.setup.call(by, "DELETE", &path).await;
        assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    }
    // The sweep decides the reported one first.
    for sql in [
        "UPDATE storage.account_holds SET retain_until = retain_until - 40 * 86400
         WHERE $1 <> ''::bytea",
        "UPDATE storage.objects SET retain_until = retain_until - 86400 *
             CASE content_id WHEN $1 THEN 41 ELSE 40 END",
    ] {
        sqlx::query(sql)
            .bind(&photo.object().to_bytes()[..])
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    left(&dir, 1).await;
    assert!(!site.is_served(&photo).await);
    assert_eq!(site.photo(&case_id, 1).await.as_ref(), Some(&file));

    // Those of somebody else are not the sender's to lose.
    let warning = json!({"outcome": "warned", "ground": "illegal", "law": "§ 201a StGB",
                         "explanation": "It shows a home.", "messages": [1],
                         "delist_media": true});
    let path = format!("/moderation/cases/{case_id}/decision");
    let (_, refused) = site.try_staff("POST", &path, Some(warning)).await;
    assert_eq!(refused["pointer"], "/delist_media", "{refused}");

    let decision = json!({"outcome": "no_action", "explanation": "It shows a garden."});
    site.decide(&case_id, decision).await;
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - 184 * 86400")
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let cleared = ws_moderation::clear_contacts_now(&site.setup.state).await;
    assert_eq!(cleared, Ok(0));
    left(&dir, 0).await;
}

#[sqlx::test(migrations = false)]
async fn a_warning_delists_the_photos_at_fault_and_says_so(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    site.chat().await;
    let owner = &site.owner;
    let mut photos = Vec::new();
    let mut report = vec![message(owner, 1, "Look outside.", 1_767_225_000)];
    for number in 2..=4 {
        let photo = site.attach(owner, &[number; 100]).await;
        let plaintext = with_attachment(number, &photo, "Your house.");
        report.push(kept(owner, &plaintext, 1_767_225_000 + u64::from(number)));
        photos.push(photo);
    }
    let served = async || {
        let mut served = Vec::new();
        for photo in &photos {
            served.push(site.is_served(photo).await);
        }
        served
    };
    let delisting = |place: i16| {
        json!({"ground": "illegal", "law": "§ 201a StGB",
               "explanation": "It shows a home.", "messages": [place], "delist_media": true})
    };

    // A complaint of the reporter ends in the same warning.
    let case_id = site.messages_case(report.clone()).await;
    let decision = json!({"outcome": "no_action", "explanation": "It is a joke between friends."});
    site.decide(&case_id, decision).await;
    let of = json!({"report_id": site.decided().await["report_id"]});
    let path = site.contest(&site.reporter, of).await;
    let mut warning = delisting(0);
    let answer = Some(reversed(Some(warning.clone())));
    let (_, refused) = site.try_staff("POST", &path, answer).await;
    assert_eq!(refused["pointer"], "/removal/delist_media", "{refused}");
    warning["messages"] = json!([1]);
    let decided = site
        .staff("POST", &path, Some(reversed(Some(warning))))
        .await;
    site.run_outbox().await;
    assert_eq!(served().await, [false, true, true], "{decided}");
    let warned = text(&decided["removal_case_id"]);
    assert_ne!(warned, case_id);
    assert_eq!(site.photo(&warned, 2).await, None);
    assert_eq!(site.photo(&warned, 3).await, Some(vec![3; 100]));

    let case_id = site.messages_case(report.split_off(1)).await;
    assert_eq!(site.photo(&case_id, 4).await, Some(vec![4; 100]));
    let mut warning = delisting(2);
    warning["outcome"] = json!("warned");
    assert_eq!(site.decide(&case_id, warning).await["delist_media"], true);
    // At once, before the storage has heard of it.
    assert_eq!(site.photo(&case_id, 4).await, None);
    site.run_outbox().await;
    assert_eq!(served().await, [false, true, false]);
    // The two warnings can be of one second, whose order no one promises.
    let warnings = site.warnings().await;
    let mut last = warnings.as_array().into_iter().flatten();
    let last = last.find(|warning| warning["case_id"] == json!(case_id));
    let last = last.unwrap_or_else(|| panic!("{warnings}"));
    assert_eq!(last["media_delisted"], true);
    assert_eq!(
        last["messages"],
        json!([{"received_at": 1_767_225_004, "text": "Your house.", "photo": true}])
    );
    let bundle = site.export(owner).await;
    assert!(bundle.contains(r#""photo":true"#), "{bundle}");
}
