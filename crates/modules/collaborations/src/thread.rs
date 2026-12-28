//! Who belongs to the message thread of an accepted request. The messaging
//! module asks, and holds the group: nothing here knows a message.

use std::collections::HashMap;

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{
    ActingRole, ActsFor, AppState, CollaborationChange, Delivery, MemberChanged,
    OrganisationMember, SignedRequest, Subscription, ThreadGroup, ThreadPeopleChanged,
    begin_acting_on, begin_read_as, begin_taking_back_on, hex, parse_hex,
};
use ws_protocol::AccountId;
use ws_protocol::terms::Side;

use crate::error::{Code, Failure};
use crate::store::{Others, announce, id, not_found, tell};
use crate::terms::{side_of, sides};

/// How many members an organisation names for one thread at most. A group holds
/// 100 devices.
const NAMED_LIMIT: i64 = 20;

/// Somebody who belongs to a thread, or would.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Person {
    pub(crate) account: AccountId,
    pub(crate) side: Side,
    /// The account of that side.
    of: AccountId,
    /// Whether they are an owner or admin of the organisation on this side.
    admin: bool,
    /// Whether an owner or admin added them, who are neither.
    pub(crate) named: bool,
}

/// The thread of a request. Each list is by account, so that the order says
/// nothing about anybody.
pub(crate) struct Thread {
    /// Who belongs to it, on both sides, each once.
    pub(crate) people: Vec<Person>,
    /// Who of an organisation would, but hides the membership and did not say
    /// that they take part. Nobody else may learn of them.
    pub(crate) waiting: Vec<Person>,
    pub(crate) open: bool,
}

fn acts_for(state: &AppState) -> Result<&dyn ActsFor, Failure> {
    state.acts_for().ok_or(Failure::Internal(
        "the app does not know who acts for an organisation",
    ))
}

/// The thread of `request`, or `None` unless it was accepted. Locks nothing.
///
/// A side that is a person belongs to it, and of an organisation its owners,
/// its admins and the members they named, without closed accounts. Whoever
/// hides the membership does only once they said so themselves. The thread is
/// closed while a block stands between the two sides, a decision withholds the
/// request, or a side has nobody.
pub(crate) async fn thread(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Option<Thread>, Failure> {
    let others = Others::of(state)?;
    let Some((accounts, _, removed, organisations)) = sides(conn, request).await? else {
        return Ok(None);
    };
    let [first, second] = accounts;
    let (mut people, mut waiting) = (Vec::new(), Vec::new());
    for (side, account) in [(Side::First, first), (Side::Second, second)] {
        if organisations.contains(&side) {
            let (shown, hidden) = members(state, conn, request, side, &account).await?;
            people.extend(shown);
            waiting.extend(hidden);
        } else {
            let (admin, named) = (false, false);
            let person = Person {
                account,
                side,
                of: account,
                admin,
                named,
            };
            people.push(person);
        }
    }
    // Somebody can own the organisation they work with. They are the person
    // then: a stable sort keeps that side, or else the first, before the other.
    people.sort_by_key(|person| (person.account, organisations.contains(&person.side)));
    people.dedup_by_key(|person| person.account);
    waiting.sort_by_key(|person| person.account);
    let ids = people.iter().chain(&waiting).map(|person| person.account);
    let ids: Vec<_> = ids.chain(accounts).collect();
    let closed = others.standing.hidden(conn, &ids).await?;
    people.retain(|person| !closed.contains(&person.account));
    let there: Vec<_> = people.iter().map(|person| person.account).collect();
    waiting.retain(|person| !closed.contains(&person.account) && !there.contains(&person.account));
    let blocked = others.blocks.blocked_between(conn, &first, &second).await?;
    let has = |side| people.iter().any(|person| person.side == side);
    let open = !removed
        && !blocked
        && !accounts.iter().any(|account| closed.contains(account))
        && has(Side::First)
        && has(Side::Second);
    Ok(Some(Thread {
        people,
        waiting,
        open,
    }))
}

/// For [`ws_core::CollaborationRequests::offered_threads`].
pub(crate) async fn offered(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
    requests: &[[u8; 16]],
) -> Result<Vec<([u8; 16], AccountId)>, Failure> {
    let mut offered = Vec::new();
    for request in requests {
        let Some(thread) = thread(state, conn, request).await? else {
            continue;
        };
        let mut waiting = thread.waiting.iter();
        if let Some(person) = waiting.find(|person| person.account == *account) {
            offered.push((*request, person.of));
        }
    }
    Ok(offered)
}

/// What was said about a member: whether an owner or admin named them, whether
/// they said themselves that they take part, and when the first of it was said.
type Said = (bool, bool, OffsetDateTime);

/// Of the `side` of `request` that is `organisation`: who belongs to the
/// thread, and who would without hiding the membership.
async fn members(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    side: Side,
    organisation: &AccountId,
) -> Result<(Vec<Person>, Vec<Person>), Failure> {
    let said: Vec<([u8; 16], bool, bool, OffsetDateTime)> = sqlx::query_as(
        "SELECT account, named, agreed, said_at FROM collaborations.thread_people
         WHERE request = $1 AND side = $2",
    )
    .bind(&request[..])
    .bind(i16::from(side.code()))
    .fetch_all(&mut *conn)
    .await?;
    let said: HashMap<_, _> = said
        .into_iter()
        .map(|(account, named, agreed, at)| (AccountId::from_bytes(account), (named, agreed, at)))
        .collect();
    // Read last, so that nobody who hides by now counts as shown.
    let members = acts_for(state)?.members(conn, organisation).await?;
    let (mut shown, mut waiting) = (Vec::new(), Vec::new());
    for member in &members {
        let (named, agreed) = counts(member, said.get(&member.account));
        let admin = member.role >= ActingRole::Admin;
        if !admin && !named {
            continue;
        }
        let person = Person {
            account: member.account,
            side,
            of: *organisation,
            admin,
            named: named && !admin,
        };
        if member.hidden && !agreed {
            waiting.push(person);
        } else {
            shown.push(person);
        }
    }
    Ok((shown, waiting))
}

/// What of `said` counts for `member`: nothing from an earlier membership.
fn counts(member: &OrganisationMember, said: Option<&Said>) -> (bool, bool) {
    match said {
        Some((named, agreed, at)) if *at >= member.joined_at => (*named, *agreed),
        _ => (false, false),
    }
}

/// The thread as the caller reads it: which side the caller is on, and the
/// group that carries it, once there is one. Not found for anybody who neither
/// belongs to it nor would. Those who hide the membership stand in it for the
/// owners and admins of their side, and each for themselves.
pub(crate) async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<(Thread, Side, Option<ThreadGroup>), Failure> {
    let caller = signed.caller().account();
    let standing = Others::of(state)?.standing;
    let conversations = state
        .conversations()
        .ok_or(Failure::Internal("the app knows no conversations"))?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let mut thread = thread(state, &mut tx, request)
        .await?
        .ok_or_else(not_found)?;
    let mut all = thread.people.iter().chain(&thread.waiting);
    let own = all.find(|person| person.account == caller);
    let own = *own.ok_or_else(not_found)?;
    thread
        .waiting
        .retain(|person| person.account == caller || (own.admin && person.side == own.side));
    let group = conversations.thread(&mut tx, request).await?;
    Ok((thread, own.side, group))
}

/// For the organisation that the caller acts for, an owner or admin names
/// `person` for the thread or takes the name back, and whoever is `person` says
/// that they take part or takes that back. A repeat converges, and so does
/// taking back what nobody said.
pub(crate) async fn say(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    person: &AccountId,
    belongs: bool,
) -> Result<(), Failure> {
    let own = signed.caller().account() == *person;
    let role = if own {
        ActingRole::Member
    } else {
        ActingRole::Admin
    };
    // Whoever is suspended hides by taking back their own word.
    let begun = if own && !belongs {
        begin_taking_back_on::<Code>(state, signed, role, person).await?
    } else {
        begin_acting_on::<Code>(state, signed, role, person).await?
    };
    let (mut tx, account, _) = begun;
    // Of two names at once the second counts the first.
    sqlx::query("SELECT 1 FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE")
        .bind(&request[..])
        .execute(&mut *tx)
        .await?;
    let found = sides(&mut tx, request).await?;
    let (accounts, _, _, organisations) = found.ok_or_else(not_found)?;
    let side = side_of(&accounts, &account).ok_or_else(not_found)?;
    let of_side = i16::from(side.code());
    // The transaction holds the organisation, so the membership does not end
    // before it does.
    let members = if organisations.contains(&side) {
        acts_for(state)?.members(&mut tx, &account).await?
    } else {
        Vec::new()
    };
    let member = members.iter().find(|member| member.account == *person);
    let said: Option<Said> = sqlx::query_as(
        "SELECT named, agreed, said_at FROM collaborations.thread_people
         WHERE request = $1 AND side = $2 AND account = $3",
    )
    .bind(&request[..])
    .bind(of_side)
    .bind(id(person))
    .fetch_optional(&mut *tx)
    .await?;
    let before = member.map_or((false, false), |member| counts(member, said.as_ref()));
    let (named, agreed) = before;
    let now = match (own, belongs) {
        (true, _) => (named, belongs),
        (false, true) => (true, agreed),
        // Named again, they say so again.
        (false, false) if named => (false, false),
        (false, false) => before,
    };
    if belongs {
        let Some(member) = member else {
            return Err(Failure::refuse(
                Code::NotAMember,
                "An organisation names its own members, and a person names nobody.",
            ));
        };
        // Nobody below admin brings themselves in.
        if own && !named && member.role < ActingRole::Admin {
            return Err(not_found());
        }
    }
    if now == before {
        return Ok(());
    }
    if belongs && now.0 && !named {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM collaborations.thread_people
             WHERE request = $1 AND side = $2 AND named AND account <> $3",
        )
        .bind(&request[..])
        .bind(of_side)
        .bind(id(person))
        .fetch_one(&mut *tx)
        .await?;
        if count >= NAMED_LIMIT {
            return Err(Failure::refuse(
                Code::ThreadPeopleLimitReached,
                "The organisation named 20 members, the most there can be.",
            ));
        }
    }
    sqlx::query(
        "DELETE FROM collaborations.thread_people
         WHERE request = $1 AND side = $2 AND account = $3",
    )
    .bind(&request[..])
    .bind(of_side)
    .bind(id(person))
    .execute(&mut *tx)
    .await?;
    if now.0 || now.1 {
        sqlx::query(
            "INSERT INTO collaborations.thread_people (request, side, account, named, agreed)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&request[..])
        .bind(of_side)
        .bind(id(person))
        .bind(now.0)
        .bind(now.1)
        .execute(&mut *tx)
        .await?;
    }
    if !belongs {
        let request = hex(request);
        announce(&mut tx, &ThreadPeopleChanged { request }).await?;
    } else if !own && !agreed && member.is_some_and(|member| member.hidden) {
        // Them alone: nobody else may learn that they are a member.
        tell(&mut tx, request, person, CollaborationChange::ThreadOffered).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// What the export of `account` holds: what was said of itself, and of its
/// members if it is an organisation. Each with the request, the organisation,
/// the member, and whether they were named and said themselves that they take
/// part.
pub(crate) async fn names(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<([u8; 16], [u8; 16], [u8; 16], bool, bool)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT request, organisation, account, named, agreed FROM (
             SELECT request, account, named, agreed,
                    CASE side WHEN 1 THEN sender ELSE recipient END AS organisation
             FROM collaborations.thread_people JOIN collaborations.requests ON id = request) p
         WHERE account = $1 OR organisation = $1 ORDER BY request, organisation, account",
    )
    .bind(id(account))
    .fetch_all(conn)
    .await
}

/// Removes what was said of `account`.
pub(crate) async fn forget(pool: &PgPool, account: &AccountId) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM collaborations.thread_people WHERE account = $1")
        .bind(id(account))
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes what was said of whoever left an organisation, also if they are back:
/// it stopped counting with the membership.
pub(crate) fn forget_former_members() -> Subscription {
    Subscription::new(
        "forget_former_members",
        |state: AppState, delivery: Delivery<MemberChanged>| async move {
            let read = |id: &str| parse_hex(id.as_bytes()).map(AccountId::from_bytes);
            let (organisation, account) = (&delivery.event.organisation, &delivery.event.account);
            let both = read(organisation).zip(read(account));
            let (organisation, account) = both.ok_or("the event names no member")?;
            let mut conn = state.pool().acquire().await?;
            let acts_for = acts_for(&state).map_err(Failure::into_handler_error)?;
            let members = acts_for.members(&mut conn, &organisation).await?;
            let member = members.iter().find(|member| member.account == account);
            sqlx::query(
                "DELETE FROM collaborations.thread_people p USING collaborations.requests r
                 WHERE r.id = p.request AND p.account = $1
                   AND $2 = CASE side WHEN 1 THEN sender ELSE recipient END
                   AND ($3::timestamptz IS NULL OR said_at < $3)",
            )
            .bind(id(&account))
            .bind(id(&organisation))
            .bind(member.map(|member| member.joined_at))
            .execute(&mut *conn)
            .await?;
            Ok(())
        },
    )
}
