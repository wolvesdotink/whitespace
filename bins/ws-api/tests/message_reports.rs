//! Reported messages with the real messaging, moderation, staff and identity
//! modules, and the check of the hub's tag that the hub binary holds.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, hex, request};
use common::hub::franking_keys;
use common::reports::{Site, id, removal, removed, reversed, text};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::MessageTagger;
use ws_crypto::SymmetricKey;
use ws_protocol::message::{MessageId, MessageRef, ReplyTo, encode_text, frank};
use ws_protocol::{ContentId, KeyId, TaggedFields, UnixTime};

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

    async fn read(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/messages");
        self.staff("GET", &path, None).await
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
    let site = Site::start(pool.clone()).await;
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
        site.read(&case_id).await,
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
    let stored: String = sqlx::query_scalar(
        "SELECT concat((SELECT string_agg(m::text, ' ') FROM moderation.messages m),
                       (SELECT string_agg(c::text, ' ') FROM moderation.cases c),
                       (SELECT string_agg(r::text, ' ') FROM moderation.reports r))",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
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
        let read = site.read(case_id).await;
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
    assert_eq!(site.read(&open).await, gone);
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
            &json!([{"received_at": 1_767_225_003, "text": "I know where you live."}])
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
