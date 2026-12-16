//! Typed events and the transactional `publish`.

use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use ws_protocol::AccountId;

use crate::Error;
use crate::name::validate_topic;

/// A domain event that modules publish through the outbox.
///
/// The payload is stored as JSON. Stored events outlive the code that wrote
/// them, so change the payload type only in backwards-compatible ways, or
/// publish a new topic.
pub trait Event: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The stable topic, for example `posts.created`.
    ///
    /// It is stored with every event and matched against subscriptions, so
    /// renaming it disconnects existing events and subscribers. See
    /// [`validate_topic`](crate::validate_topic) for the allowed format.
    const TOPIC: &'static str;

    /// Every account the payload names.
    ///
    /// [`publish`] records them next to the event. When one of them is
    /// deleted, ws-core removes the event once every handler is done with
    /// every event that names the account (see
    /// [`erase_account`](crate::erase_account)). An account the payload
    /// names but this method leaves out would stay in the outbox after its
    /// deletion, so list each one.
    fn accounts(&self) -> Vec<AccountId>;
}

/// An event as stored in the outbox.
#[derive(Debug, Clone, PartialEq)]
pub struct EventEnvelope {
    /// A UUIDv7, unique per published event. Handlers can use it to detect
    /// a redelivery.
    pub id: Uuid,
    /// The event's [`Event::TOPIC`].
    pub topic: String,
    /// The event serialised as JSON.
    pub payload: serde_json::Value,
    /// When `publish` was called.
    pub occurred_at: OffsetDateTime,
}

impl EventEnvelope {
    /// Wraps `event` in a new envelope with a fresh id and the current time.
    ///
    /// Fails if the topic is invalid or the event cannot be serialised.
    pub fn new<E: Event>(event: &E) -> Result<Self, Error> {
        validate_topic(E::TOPIC)?;
        Ok(Self {
            id: Uuid::now_v7(),
            topic: E::TOPIC.to_owned(),
            payload: serde_json::to_value(event)?,
            occurred_at: OffsetDateTime::now_utc(),
        })
    }

    /// Turns the payload back into `E`.
    ///
    /// Fails if the stored topic is not `E::TOPIC` or the payload does not
    /// match `E`.
    pub fn decode<E: Event>(&self) -> Result<E, Error> {
        if self.topic != E::TOPIC {
            return Err(Error::TopicMismatch {
                expected: E::TOPIC,
                actual: self.topic.clone(),
            });
        }
        Ok(E::deserialize(&self.payload)?)
    }
}

/// Writes `event` to the outbox inside `tx` and returns its id.
///
/// The event becomes visible to dispatchers only when `tx` commits, and
/// disappears with it on rollback. Write the domain change and its event
/// through the same transaction, and both happen or neither does.
///
/// The event and its deliveries are written by one statement, so `tx` never
/// holds the event without its deliveries. The event is queued for every
/// handler subscribed to its topic as that statement sees the
/// subscriptions inside `tx`. A handler that subscribes later never sees
/// it. If no handler is subscribed, the event is stored and never
/// delivered.
///
/// The same statement records the accounts of [`Event::accounts`] in
/// `ws_core.event_accounts`, so the event can be found and removed when
/// one of them is deleted.
///
/// There is deliberately no variant that takes a pool or a bare connection:
/// an event written outside a transaction could survive a rolled-back
/// domain change.
pub async fn publish<E: Event>(
    tx: &mut Transaction<'_, Postgres>,
    event: &E,
) -> Result<Uuid, Error> {
    let envelope = EventEnvelope::new(event)?;
    let mut accounts: Vec<Vec<u8>> = event
        .accounts()
        .iter()
        .map(|a| a.as_bytes().to_vec())
        .collect();
    accounts.sort_unstable();
    accounts.dedup();
    sqlx::query(
        "WITH event AS ( \
             INSERT INTO ws_core.events (id, topic, payload, occurred_at, accounts_recorded) \
             VALUES ($1, $2, $3, $4, true) \
             RETURNING id, topic \
         ), named AS ( \
             INSERT INTO ws_core.event_accounts (event_id, account) \
             SELECT event.id, a FROM event, unnest($5::bytea[]) AS a \
         ) \
         INSERT INTO ws_core.deliveries (event_id, handler) \
         SELECT event.id, s.handler \
         FROM event JOIN ws_core.subscriptions s ON s.topic = event.topic",
    )
    .bind(envelope.id)
    .bind(&envelope.topic)
    .bind(&envelope.payload)
    .bind(envelope.occurred_at)
    .bind(&accounts)
    .execute(&mut **tx)
    .await?;
    Ok(envelope.id)
}

/// Writes every event of `events` to the outbox inside `tx`, in one
/// statement, and returns their ids in order.
///
/// It does what [`publish`] does for each event, so the events, their
/// accounts and their deliveries commit together or not at all. One
/// statement keeps the time a caller spends writing them, and so the time
/// it holds its locks, short however many events there are.
pub async fn publish_all<E: Event>(
    tx: &mut Transaction<'_, Postgres>,
    events: &[E],
) -> Result<Vec<Uuid>, Error> {
    let mut ids = Vec::with_capacity(events.len());
    let mut topics = Vec::with_capacity(events.len());
    let mut payloads = Vec::with_capacity(events.len());
    let mut times = Vec::with_capacity(events.len());
    let mut named_events = Vec::new();
    let mut named_accounts: Vec<Vec<u8>> = Vec::new();
    for event in events {
        let envelope = EventEnvelope::new(event)?;
        let mut accounts: Vec<Vec<u8>> = event
            .accounts()
            .iter()
            .map(|a| a.as_bytes().to_vec())
            .collect();
        accounts.sort_unstable();
        accounts.dedup();
        for account in accounts {
            named_events.push(envelope.id);
            named_accounts.push(account);
        }
        ids.push(envelope.id);
        topics.push(envelope.topic);
        payloads.push(envelope.payload);
        times.push(envelope.occurred_at);
    }
    if ids.is_empty() {
        return Ok(ids);
    }
    sqlx::query(
        "WITH event AS ( \
             INSERT INTO ws_core.events (id, topic, payload, occurred_at, accounts_recorded) \
             SELECT i, t, p, o, true \
             FROM unnest($1::uuid[], $2::text[], $3::jsonb[], $4::timestamptz[]) \
                 WITH ORDINALITY AS u (i, t, p, o, n) \
             ORDER BY n \
             RETURNING id, topic \
         ), named AS ( \
             INSERT INTO ws_core.event_accounts (event_id, account) \
             SELECT e, a FROM unnest($5::uuid[], $6::bytea[]) AS u (e, a) \
         ) \
         INSERT INTO ws_core.deliveries (event_id, handler) \
         SELECT event.id, s.handler \
         FROM event JOIN ws_core.subscriptions s ON s.topic = event.topic",
    )
    .bind(&ids)
    .bind(&topics)
    .bind(&payloads)
    .bind(&times)
    .bind(&named_events)
    .bind(&named_accounts)
    .execute(&mut **tx)
    .await?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Created {
        n: u32,
    }
    impl Event for Created {
        const TOPIC: &'static str = "test.created";
        fn accounts(&self) -> Vec<AccountId> {
            Vec::new()
        }
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct Other;
    impl Event for Other {
        const TOPIC: &'static str = "test.other";
        fn accounts(&self) -> Vec<AccountId> {
            Vec::new()
        }
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct BadTopic;
    impl Event for BadTopic {
        const TOPIC: &'static str = "Test Bad";
        fn accounts(&self) -> Vec<AccountId> {
            Vec::new()
        }
    }

    #[test]
    fn envelope_round_trips() -> Result<(), Error> {
        let envelope = EventEnvelope::new(&Created { n: 7 })?;
        assert_eq!(envelope.topic, "test.created");
        assert_eq!(envelope.id.get_version_num(), 7);
        assert_eq!(envelope.decode::<Created>()?, Created { n: 7 });
        Ok(())
    }

    #[test]
    fn decode_rejects_other_topics() -> Result<(), Error> {
        let envelope = EventEnvelope::new(&Created { n: 1 })?;
        assert!(matches!(
            envelope.decode::<Other>(),
            Err(Error::TopicMismatch { .. })
        ));
        Ok(())
    }

    #[test]
    fn decode_reports_payload_mismatch() -> Result<(), Error> {
        let mut envelope = EventEnvelope::new(&Created { n: 1 })?;
        envelope.payload = serde_json::json!({ "n": "not a number" });
        assert!(matches!(
            envelope.decode::<Created>(),
            Err(Error::Payload(_))
        ));
        Ok(())
    }

    #[test]
    fn new_rejects_invalid_topics() {
        assert!(matches!(
            EventEnvelope::new(&BadTopic),
            Err(Error::InvalidTopic { .. })
        ));
    }
}
