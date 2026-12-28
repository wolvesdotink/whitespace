//! Decisions of cases.

use std::collections::BTreeSet;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{
    AccountStanding, AccountSuspended, AccountSuspension, AppState, Area, AreaView, BlockCheck,
    CollaborationDrafts, CollaborationRequests, ManifestRecords, MarkedAsAd, MediaDelisting,
    MessageAttachments, MessagesWarned, PagePictures, PostAreaRemoved, PostTopicRemoved,
    ProfileField, ProfileWords, PublishedComments, PublishedPosts, PublishedProfiles,
    PublishedStories, ReportDecided, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffResource, Standing,
};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::earlier::{Footing, earlier, names};
use super::known::{matched, refuse_match, refute};
use super::notice::{Removal, publish_removal, silence};
use super::orders::unanswered;
use super::preserved::preserve;
use super::suspension::ended;
use super::taken_back::taken_back;
use super::unfounded::{Marks, lift_of_removed, mark, marks_of};
use super::{
    Content, Named, PageOf, PageSources, Written, author, begin, case_content, id16, messages,
    started_by,
};
use crate::error::{Code, Failure};
use crate::{
    CaseState, Category, Closing, Ground, NOTICE_WAITS_SECS, NotFollowed, Outcome, Reach,
    StartedBy, SuspensionEnd, TakenBack, UnfoundedMeasure, hex,
};

/// What a removal does to the account of the content's author.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sanction {
    /// Suspends it until this time.
    Suspend(i64),
    /// Closes it.
    Close(Closing),
}

/// What a removal rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Basis {
    /// The ground `illegal`, with the law the moderator names, and whether
    /// the moderator chose to delist the media of the removed post.
    Illegal {
        /// The law the content breaks.
        law: String,
        /// Whether every object of the post's manifest is delisted.
        delist_media: bool,
        /// Whether it is terrorist content, which the hub then keeps
        /// ([`preserve`]).
        terrorist: bool,
    },
    /// The ground `guideline`, with the rule the content breaks.
    Guideline(Category),
}

impl Basis {
    /// The columns of a decision with `outcome` that rests on this, see
    /// [`Ruling::columns`].
    fn columns(
        &self,
        outcome: Outcome,
    ) -> (Outcome, Option<Ground>, Option<&str>, Option<Category>) {
        match self {
            Self::Illegal { law, .. } => (outcome, Some(Ground::Illegal), Some(law), None),
            Self::Guideline(rule) => (outcome, Some(Ground::Guideline), None, Some(*rule)),
        }
    }
}

/// What a moderator decided, with what it rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ruling {
    /// No action, and why an order of an authority is not followed, if one
    /// names the content.
    NoAction(Option<NotFollowed>),
    /// The content is no longer shown, and the removal does this to the
    /// author's account too, if anything.
    Removed(Basis, Option<Sanction>),
    /// The post stays and loses this topic, by this rule of the guidelines.
    TopicRemoved(Category, String),
    /// The post stays and is no longer about the place with this id, by this
    /// rule of the guidelines.
    AreaRemoved(Category, String),
    /// The post or story stays, with the hub's mark that it is an
    /// advertisement, by the rule [`Category::UnlabelledAd`].
    MarkedAsAd,
    /// Messages broke the law or a rule. The hub cannot take them back, tells
    /// their author, and does this to the author's account too, if anything.
    Warned(Basis, Option<Sanction>),
    /// An appeal case: the reviewer was wrong, the comment is published.
    AppealUpheld,
    /// An appeal case: the reviewer's verdict stands.
    AppealRejected,
}

impl Ruling {
    /// The outcome, the ground, the law and the rule, as stored and
    /// answered.
    pub(crate) fn columns(&self) -> (Outcome, Option<Ground>, Option<&str>, Option<Category>) {
        match self {
            Self::NoAction(_) => (Outcome::NoAction, None, None, None),
            Self::Removed(basis, _) => basis.columns(Outcome::Removed),
            Self::Warned(basis, _) => basis.columns(Outcome::Warned),
            Self::TopicRemoved(rule, _) => (
                Outcome::TopicRemoved,
                Some(Ground::Guideline),
                None,
                Some(*rule),
            ),
            Self::AreaRemoved(rule, _) => (
                Outcome::AreaRemoved,
                Some(Ground::Guideline),
                None,
                Some(*rule),
            ),
            Self::MarkedAsAd => (
                Outcome::MarkedAsAd,
                Some(Ground::Guideline),
                None,
                Some(Category::UnlabelledAd),
            ),
            Self::AppealUpheld => (Outcome::AppealUpheld, None, None, None),
            Self::AppealRejected => (Outcome::AppealRejected, None, None, None),
        }
    }

    /// Whether the decision delists the media of the removed post, or the
    /// photos of the messages it warns for.
    pub(crate) fn delists_media(&self) -> bool {
        matches!(
            self,
            Self::Removed(
                Basis::Illegal {
                    delist_media: true,
                    ..
                },
                _
            ) | Self::Warned(
                Basis::Illegal {
                    delist_media: true,
                    ..
                },
                _
            )
        )
    }

    /// Whether the decision removes the content as terrorist content.
    pub(crate) fn terrorist(&self) -> bool {
        matches!(
            self,
            Self::Removed(
                Basis::Illegal {
                    terrorist: true,
                    ..
                },
                _
            )
        )
    }

    /// What the decision does to the author's account, if anything.
    fn sanction(&self) -> Option<Sanction> {
        match self {
            Self::Removed(_, sanction) | Self::Warned(_, sanction) => *sanction,
            Self::NoAction(_)
            | Self::TopicRemoved(..)
            | Self::AreaRemoved(..)
            | Self::MarkedAsAd
            | Self::AppealUpheld
            | Self::AppealRejected => None,
        }
    }

    /// The topic the decision takes off the post, if it takes one.
    pub(crate) fn topic(&self) -> Option<&str> {
        match self {
            Self::TopicRemoved(_, topic) => Some(topic),
            Self::NoAction(_)
            | Self::Removed(..)
            | Self::AreaRemoved(..)
            | Self::MarkedAsAd
            | Self::Warned(..)
            | Self::AppealUpheld
            | Self::AppealRejected => None,
        }
    }

    /// The id of the place the decision takes off the post, if it takes one.
    pub(crate) fn area(&self) -> Option<&str> {
        match self {
            Self::AreaRemoved(_, area) => Some(area),
            Self::NoAction(_)
            | Self::Removed(..)
            | Self::TopicRemoved(..)
            | Self::MarkedAsAd
            | Self::Warned(..)
            | Self::AppealUpheld
            | Self::AppealRejected => None,
        }
    }

    /// That place as answers name it, `None` also for one that left the list.
    pub(crate) fn area_view(&self) -> Option<AreaView> {
        self.area().and_then(Area::from_id).map(AreaView::from)
    }

    /// Until when the decision suspends the author, and what closing their
    /// account rests on, as stored and answered.
    pub(crate) fn sanction_columns(&self) -> (Option<i64>, Option<Closing>) {
        match self.sanction() {
            None => (None, None),
            Some(Sanction::Suspend(until)) => (Some(until), None),
            Some(Sanction::Close(closing)) => (None, Some(closing)),
        }
    }

    /// Why an order of an authority is not followed, as stored and answered.
    pub(crate) fn not_followed(&self) -> Option<NotFollowed> {
        match self {
            Self::NoAction(reason) => *reason,
            Self::Removed(..)
            | Self::TopicRemoved(..)
            | Self::AreaRemoved(..)
            | Self::MarkedAsAd
            | Self::Warned(..)
            | Self::AppealUpheld
            | Self::AppealRejected => None,
        }
    }

    /// Whether this is an appeal outcome.
    pub(crate) fn is_appeal(&self) -> bool {
        matches!(self, Self::AppealUpheld | Self::AppealRejected)
    }
}

/// A decision as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decision {
    pub(crate) ruling: Ruling,
    pub(crate) explanation: String,
    /// The fields a removal of a profile names, in order, or the picture for a
    /// removal of a page's picture alone; empty for every other decision.
    pub(crate) fields: Vec<ProfileField>,
    /// Whether the known pictures of the case are those that the list knows,
    /// in a removal of such a case; `None` for every other decision.
    pub(crate) matched: Option<bool>,
    /// The places in their case of the messages a warning is about, in order;
    /// empty for every other decision.
    pub(crate) messages: Vec<i16>,
}

/// What a decision withheld.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Withheld {
    /// Whether it withheld the content, or a field of the profile: false for
    /// no action, for a removal of content that was gone before it, for one of a
    /// topic and for the mark of an advertisement, which leave the post.
    pub(crate) any: bool,
    /// The fields of the profile it withheld, in order, or the picture of a
    /// page that it withheld alone.
    pub(crate) fields: Vec<ProfileField>,
    /// Whom to tell of a page it withheld: the organisation, or its owners
    /// while it has no account. Empty for a decision read later.
    told: Vec<AccountId>,
    /// Who owns the organisation that published what it withheld, if that has
    /// an account of its own. Empty for a decision read later.
    owners: Vec<AccountId>,
}

impl From<bool> for Withheld {
    fn from(any: bool) -> Self {
        Self {
            any,
            ..Self::default()
        }
    }
}

/// A decision the hub holds, with what the hub adds to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decided {
    pub(crate) decision: Decision,
    pub(crate) withheld: Withheld,
    /// How many earlier removals a suspension for repeated breaches rests on.
    pub(crate) counted_removals: Option<i32>,
    /// How a moderator ended its suspension early, and who, if one did.
    pub(crate) suspension_end: Option<(SuspensionEnd, StaffId)>,
    pub(crate) started_by: StartedBy,
    pub(crate) automated: bool,
    pub(crate) reach: Reach,
    pub(crate) ends_at: Option<i64>,
    pub(crate) staff: StaffId,
    pub(crate) decided_at: i64,
    /// Until when at the latest its author reads nothing of it, see
    /// [`super::tell`]. `None` once they can.
    pub(crate) untold_until: Option<i64>,
    /// Whether nobody can let them read it before then, since an authority
    /// forbids it.
    pub(crate) silent: bool,
    /// Since when it no longer holds because no order does that it rested on.
    pub(crate) fell_at: Option<i64>,
    /// When and why staff took it back, and who, if somebody did.
    pub(crate) taken_back: Option<(TakenBack, StaffId)>,
}

impl Decided {
    /// Whether it restricts its author in anything, so that they read a
    /// statement of it.
    pub(super) fn restricts(&self) -> bool {
        let ruling = &self.decision.ruling;
        let removes = match ruling {
            Ruling::NoAction(_) | Ruling::AppealUpheld | Ruling::AppealRejected => return false,
            Ruling::TopicRemoved(..)
            | Ruling::AreaRemoved(..)
            | Ruling::MarkedAsAd
            | Ruling::Warned(..) => true,
            Ruling::Removed(..) => ruling.terrorist() || !self.decision.fields.is_empty(),
        };
        removes || self.withheld.any || ruling.sanction_columns() != (None, None)
    }

    /// Whether it delisted media: of content it withheld, or photos of the
    /// messages it warned for.
    pub(crate) fn delisted(&self) -> bool {
        let ruling = &self.decision.ruling;
        ruling.delists_media() && (self.withheld.any || matches!(ruling, Ruling::Warned(..)))
    }
}

/// The columns of a decision `d` that say until when its author reads nothing of
/// it, and whether an authority forbids it. `$2` is [`NOTICE_WAITS_SECS`].
macro_rules! untold_columns {
    () => {
        "CASE WHEN d.untold THEN greatest(
             d.decided_at + CASE WHEN d.matched THEN $2::bigint ELSE 0 END,
             (SELECT max(o.silent_until)
              FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
              WHERE n.case_id = d.case_id AND NOT o.not_an_order AND n.rests IS NOT NULL)) END AS untold_until,
         d.untold AND (d.matched IS NOT TRUE OR EXISTS (
             SELECT FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
             WHERE n.case_id = d.case_id AND NOT o.not_an_order AND n.rests IS NOT NULL
               AND o.silent_until > extract(epoch FROM now()))) AS silent_now"
    };
}

/// The decision of `case_id`, if a moderator decided it.
pub(super) async fn decision_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Option<Decided>, Failure> {
    let row = sqlx::query(concat!(
        "SELECT outcome, ground, law, rule, explanation, started_by, automated, reach, ends_at,
                staff, decided_at, delist_media, withheld, suspended_until, closed, fields,
                withheld_fields, counted_removals, suspension_ended_at, suspension_end_reasons,
                suspension_end_staff, terrorist, not_followed, matched, topic, area, messages, fell_at,
                taken_back_at, take_back_reasons, take_back_staff, ",
        untold_columns!(),
        " FROM moderation.decisions d WHERE case_id = $1",
    ))
    .bind(&case_id[..])
    .bind(NOTICE_WAITS_SECS)
    .fetch_optional(&mut *conn)
    .await?;
    row.as_ref().map(decided).transpose()
}

/// Until when the author of the decision of `case_id` reads nothing of it, and
/// whether an authority forbids it.
async fn untold(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<(Option<i64>, bool), sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        untold_columns!(),
        " FROM moderation.decisions d WHERE case_id = $1",
    ))
    .bind(&case_id[..])
    .bind(NOTICE_WAITS_SECS)
    .fetch_one(conn)
    .await
}

/// The decision a row of `moderation.decisions` holds.
pub(super) fn decided(row: &PgRow) -> Result<Decided, Failure> {
    let inconsistent = || Failure::Internal("a stored decision is inconsistent");
    let ground = row
        .try_get::<Option<&str>, _>("ground")?
        .map(|ground| Ground::parse(ground).ok_or_else(inconsistent))
        .transpose()?;
    let rule = row
        .try_get::<Option<&str>, _>("rule")?
        .map(|rule| Category::parse(rule).ok_or_else(inconsistent))
        .transpose()?;
    let law: Option<String> = row.try_get("law")?;
    let delist_media = row.try_get("delist_media")?;
    let terrorist = row.try_get("terrorist")?;
    let closed = row
        .try_get::<Option<&str>, _>("closed")?
        .map(|closed| Closing::parse(closed).ok_or_else(inconsistent))
        .transpose()?;
    let suspended: Option<i64> = row.try_get("suspended_until")?;
    let not_followed = row
        .try_get::<Option<&str>, _>("not_followed")?
        .map(|reason| NotFollowed::parse(reason).ok_or_else(inconsistent))
        .transpose()?;
    let sanction = closed
        .map(Sanction::Close)
        .or(suspended.map(Sanction::Suspend));
    let ruling = match (Outcome::parse(row.try_get("outcome")?), ground, law, rule) {
        (Some(Outcome::NoAction), None, None, None) => Ruling::NoAction(not_followed),
        (Some(Outcome::Removed), Some(Ground::Illegal), Some(law), None) => {
            let basis = Basis::Illegal {
                law,
                delist_media,
                terrorist,
            };
            Ruling::Removed(basis, sanction)
        }
        (Some(Outcome::Warned), Some(Ground::Illegal), Some(law), None) => {
            let basis = Basis::Illegal {
                law,
                delist_media,
                terrorist,
            };
            Ruling::Warned(basis, sanction)
        }
        _ if delist_media || terrorist => return Err(inconsistent()),
        (Some(Outcome::Removed), Some(Ground::Guideline), None, Some(rule)) => {
            Ruling::Removed(Basis::Guideline(rule), sanction)
        }
        (Some(Outcome::Warned), Some(Ground::Guideline), None, Some(rule)) => {
            Ruling::Warned(Basis::Guideline(rule), sanction)
        }
        (Some(Outcome::TopicRemoved), Some(Ground::Guideline), None, Some(rule)) => {
            let topic: Option<String> = row.try_get("topic")?;
            Ruling::TopicRemoved(rule, topic.ok_or_else(inconsistent)?)
        }
        (Some(Outcome::AreaRemoved), Some(Ground::Guideline), None, Some(rule)) => {
            let area: Option<String> = row.try_get("area")?;
            Ruling::AreaRemoved(rule, area.ok_or_else(inconsistent)?)
        }
        (
            Some(Outcome::MarkedAsAd),
            Some(Ground::Guideline),
            None,
            Some(Category::UnlabelledAd),
        ) => Ruling::MarkedAsAd,
        (Some(Outcome::AppealUpheld), None, None, None) => Ruling::AppealUpheld,
        (Some(Outcome::AppealRejected), None, None, None) => Ruling::AppealRejected,
        _ => return Err(inconsistent()),
    };
    Ok(Decided {
        decision: Decision {
            ruling,
            explanation: row.try_get("explanation")?,
            fields: profile_fields(row, "fields")?,
            matched: row.try_get("matched")?,
            messages: row.try_get("messages")?,
        },
        withheld: Withheld {
            any: row.try_get("withheld")?,
            fields: profile_fields(row, "withheld_fields")?,
            ..Withheld::default()
        },
        counted_removals: row.try_get("counted_removals")?,
        suspension_end: ended(row)?,
        started_by: started_by(row)?,
        automated: row.try_get("automated")?,
        reach: Reach::parse(row.try_get("reach")?).ok_or_else(inconsistent)?,
        ends_at: row.try_get("ends_at")?,
        staff: StaffId::from_bytes(id16(row.try_get("staff")?)?),
        decided_at: row.try_get("decided_at")?,
        untold_until: row.try_get("untold_until")?,
        silent: row.try_get("silent_now")?,
        fell_at: row.try_get("fell_at")?,
        taken_back: taken_back(row)?,
    })
}

/// The fields of a profile that the text array `column` of `row` names.
pub(super) fn profile_fields(
    row: &PgRow,
    column: &'static str,
) -> Result<Vec<ProfileField>, Failure> {
    row.try_get::<Vec<String>, _>(column)?
        .iter()
        .map(|name| ProfileField::parse(name))
        .collect::<Option<_>>()
        .ok_or(Failure::Internal("a stored field of a profile is unknown"))
}

/// The names of `fields` as a text array holds them.
pub(super) fn field_names(fields: &[ProfileField]) -> Vec<&'static str> {
    fields.iter().map(|field| field.as_str()).collect()
}

/// The ids of `accounts` as a query binds them.
pub(super) fn account_ids(accounts: &[AccountId]) -> Vec<&[u8]> {
    accounts.iter().map(|id| &id.as_bytes()[..]).collect()
}

/// The modules through which a decision withholds content, delists
/// media, suspends an author or closes their account and publishes a comment
/// on an upheld appeal, in the decision's transaction.
pub(crate) struct Restrictions<'a> {
    /// For the publication of a comment on an upheld appeal, and nothing else.
    pub(crate) state: &'a AppState,
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) comments: &'a dyn PublishedComments,
    pub(crate) stories: &'a dyn PublishedStories,
    pub(crate) profiles: &'a dyn PublishedProfiles,
    pub(crate) pages: PageSources<'a>,
    /// `None` in an app whose pages have no pictures.
    pub(crate) pictures: Option<&'a dyn PagePictures>,
    pub(crate) requests: &'a dyn CollaborationRequests,
    /// `None` in an app without collaborations.
    pub(crate) drafts: Option<&'a dyn CollaborationDrafts>,
    /// For what a removal as terrorist content keeps, and nothing else.
    pub(crate) manifests: Option<&'a dyn ManifestRecords>,
    pub(crate) delisting: &'a dyn MediaDelisting,
    pub(crate) attachments: Option<&'a dyn MessageAttachments>,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) blocks: &'a dyn BlockCheck,
    pub(crate) suspension: &'a dyn AccountSuspension,
    pub(crate) directory: &'a dyn ws_core::KeyDirectory,
}

impl Restrictions<'_> {
    /// [`CollaborationDrafts::story_removal_changed`].
    async fn story_removal_changed(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        story: &ContentId,
    ) -> Result<bool, Failure> {
        Ok(match self.drafts {
            Some(drafts) => drafts.story_removal_changed(tx, story).await?,
            None => false,
        })
    }

    /// [`CollaborationDrafts::request_removal_changed`].
    async fn request_removal_changed(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        request: &[u8; 16],
    ) -> Result<(), Failure> {
        if let Some(drafts) = self.drafts {
            drafts.request_removal_changed(tx, request).await?;
        }
        Ok(())
    }

    /// Withholds `content`, or `fields` of a profile or a page, for the case
    /// `case_id`, and the media of the draft that a story ran or of those of a
    /// request. Returns what is
    /// withheld: nothing of content that is gone or of a story that ended, unless
    /// its draft has media, and nothing of a field that says other words or a
    /// picture that is another one by now.
    pub(super) async fn withhold(
        &self,
        conn: &mut Transaction<'static, Postgres>,
        content: &Content,
        fields: &[ProfileField],
        case_id: [u8; 16],
    ) -> Result<Withheld, Failure> {
        Ok(match &content.named {
            Named::Post(id) => {
                let any = self.posts.withhold(conn, id, case_id).await?;
                self.published(conn, any, content.author).await?
            }
            Named::Comment { comment_id, .. } => self
                .comments
                .withhold(conn, comment_id, case_id)
                .await?
                .into(),
            Named::Story(id) => {
                let any = self.stories.withhold(conn, id, case_id).await?;
                let any = self.story_removal_changed(conn, id).await? || any;
                self.published(conn, any, content.author).await?
            }
            Named::Profile(words) => match (&content.author, words) {
                (Some(account), Some(words)) => {
                    let of_words = fields.iter().filter(|f| **f != ProfileField::Picture);
                    let of_words: Vec<_> = of_words.copied().collect();
                    let withheld = self
                        .profiles
                        .withhold(conn, account, words, &of_words, case_id);
                    let mut withheld = withheld.await?;
                    // The last of the fields in their order.
                    if of_words.len() < fields.len()
                        && self
                            .withhold_picture(conn, account, content, case_id)
                            .await?
                    {
                        withheld.push(ProfileField::Picture);
                    }
                    let fields = withheld;
                    Withheld {
                        any: !fields.is_empty(),
                        fields,
                        ..Withheld::default()
                    }
                }
                (None, _) | (_, None) => Withheld::default(),
            },
            // No device gives a message back: a warning withholds nothing.
            Named::Messages(_) => Withheld::default(),
            Named::Page { of, id, words } => {
                let organisation = AccountId::from_bytes(*id);
                let voice = match of {
                    PageOf::Organisation => self.owners_of_voice(conn, &organisation).await?,
                    PageOf::Project => None,
                };
                let pages = self.pages.of(*of);
                let website = words.website.as_deref();
                let withheld = if fields.is_empty() {
                    pages.withhold(conn, id, website, case_id).await?
                } else {
                    let owners = pages.owners(conn, id).await?;
                    let owners = self.standing_owners(conn, owners).await?;
                    self.withhold_picture(conn, &organisation, content, case_id)
                        .await?
                        .then_some(owners)
                };
                let Some(told) = withheld else {
                    return Ok(Withheld::default());
                };
                let (told, owners) = match voice {
                    Some(owners) => (vec![organisation], owners),
                    None => (told, Vec::new()),
                };
                Withheld {
                    any: true,
                    fields: fields.to_vec(),
                    told,
                    owners,
                }
            }
            Named::Request { id, .. } => {
                let any = self.requests.withhold_request(conn, id, case_id).await?;
                self.request_removal_changed(conn, id).await?;
                self.published(conn, any, content.author).await?
            }
        })
    }

    /// Takes `topic` off the post that `content` is. Returns whom to tell, or
    /// `None` when the post does not have it. Locks as [`Self::withhold`].
    async fn take_topic(
        &self,
        conn: &mut PgConnection,
        content: &Content,
        topic: &str,
    ) -> Result<Option<Withheld>, Failure> {
        let Named::Post(id) = &content.named else {
            return Err(Failure::invalid_decision(
                "/outcome",
                "Only a post has a topic to take off.",
            ));
        };
        if !self.posts.take_topic(conn, id, topic).await? {
            return Ok(None);
        }
        let told = self.published(conn, true, content.author).await?;
        Ok(Some(Withheld { any: false, ..told }))
    }

    /// Takes the place `area` off the post, as [`Self::take_topic`] a topic.
    async fn take_area(
        &self,
        conn: &mut PgConnection,
        content: &Content,
        area: &str,
    ) -> Result<Option<Withheld>, Failure> {
        let Named::Post(id) = &content.named else {
            return Err(Failure::invalid_decision(
                "/outcome",
                "Only a post is about a place to take off.",
            ));
        };
        if !self.posts.take_area(conn, id, area).await? {
            return Ok(None);
        }
        let told = self.published(conn, true, content.author).await?;
        Ok(Some(Withheld { any: false, ..told }))
    }

    /// Marks the post or story that `content` is as an advertisement, or with
    /// `marked` false takes that mark off again. Returns whom to tell, or `None`
    /// when that changes nothing. Locks as [`Self::withhold`].
    pub(super) async fn mark_as_ad(
        &self,
        conn: &mut PgConnection,
        content: &Content,
        marked: bool,
    ) -> Result<Option<Withheld>, Failure> {
        let changed = match &content.named {
            Named::Post(id) => self.posts.mark_as_ad(conn, id, marked).await?,
            Named::Story(id) => self.stories.mark_as_ad(conn, id, marked).await?,
            Named::Comment { .. }
            | Named::Profile(_)
            | Named::Page { .. }
            | Named::Request { .. }
            | Named::Messages(_) => {
                return Err(Failure::invalid_decision(
                    "/outcome",
                    "Only a post or a story has a label to miss.",
                ));
            }
        };
        if !changed {
            return Ok(None);
        }
        let told = self.published(conn, true, content.author).await?;
        Ok(Some(Withheld { any: false, ..told }))
    }

    /// Withholds the picture the case of `content` is about, if `page` still
    /// has it.
    pub(super) async fn withhold_picture(
        &self,
        conn: &mut PgConnection,
        page: &AccountId,
        content: &Content,
        case_id: [u8; 16],
    ) -> Result<bool, Failure> {
        Ok(match (self.pictures, &content.picture) {
            (Some(pictures), Some(picture)) => {
                pictures.withhold(conn, page, picture, case_id).await?
            }
            (None, _) | (_, None) => false,
        })
    }

    /// Whom to tell that the picture of a page is removed: an organisation with
    /// an account, and otherwise the owners.
    pub(super) async fn whom_to_tell(
        &self,
        conn: &mut PgConnection,
        of: PageOf,
        id: &[u8; 16],
    ) -> Result<Vec<AccountId>, Failure> {
        let page = AccountId::from_bytes(*id);
        if of == PageOf::Organisation && self.owners_of_voice(conn, &page).await?.is_some() {
            return Ok(vec![page]);
        }
        let owners = self.pages.of(of).owners(conn, id).await?;
        self.standing_owners(conn, owners).await
    }

    /// Those of `owners` whose accounts stand, with their standing locked, so
    /// that a deletion comes after the event that tells them.
    async fn standing_owners(
        &self,
        conn: &mut PgConnection,
        owners: Vec<AccountId>,
    ) -> Result<Vec<AccountId>, Failure> {
        let standings = self.standing.lock_standing(conn, &owners).await?;
        let owners = owners.into_iter().zip(standings);
        let owners = owners.filter(|(_, standing)| *standing != Standing::Deleted);
        Ok(owners.map(|(owner, _)| owner).collect())
    }

    /// What a removal of something that `author` published or sent withheld, if
    /// `any`.
    async fn published(
        &self,
        conn: &mut PgConnection,
        any: bool,
        author: Option<AccountId>,
    ) -> Result<Withheld, Failure> {
        let owners = match author.filter(|_| any) {
            Some(author) => self.owners_of_voice(conn, &author).await?,
            None => None,
        };
        Ok(Withheld {
            any,
            owners: owners.unwrap_or_default(),
            ..Withheld::default()
        })
    }

    /// The owners of `organisation` whose accounts stand, with their standing
    /// locked, so that a deletion finds them on the decision. `None` for the
    /// account of a person and for an organisation without one.
    async fn owners_of_voice(
        &self,
        conn: &mut PgConnection,
        organisation: &AccountId,
    ) -> Result<Option<Vec<AccountId>>, Failure> {
        let mut accounts = self
            .pages
            .organisations
            .owners(conn, organisation.as_bytes())
            .await?;
        if accounts.is_empty() {
            return Ok(None);
        }
        accounts.push(*organisation);
        let standings = self.standing.lock_standing(conn, &accounts).await?;
        if standings.last() != Some(&Standing::Organisation) {
            return Ok(None);
        }
        let owners = accounts.into_iter().zip(standings);
        let owners = owners.filter(|(_, standing)| *standing == Standing::Active);
        Ok(Some(owners.map(|(owner, _)| owner).collect()))
    }

    async fn lift_picture(
        &self,
        conn: &mut PgConnection,
        page: &AccountId,
        case_id: [u8; 16],
    ) -> Result<(), Failure> {
        if let Some(pictures) = self.pictures {
            pictures.lift(conn, page, case_id).await?;
        }
        Ok(())
    }

    /// Lifts the withholding of `content` by the case `case_id`. A post and a
    /// story know one case that withholds them, so they pass to the next; all
    /// else knows each case, and a comment never has a second.
    pub(super) async fn lift(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        content: &Content,
        case_id: [u8; 16],
    ) -> Result<(), Failure> {
        match &content.named {
            Named::Post(id) => {
                let next = also_withholds(tx, content, case_id).await?;
                self.posts.lift(tx, id, case_id, next).await?;
                still_next(tx, content, case_id, next).await?;
            }
            Named::Comment { comment_id, .. } => {
                self.comments.lift(tx, comment_id, case_id).await?;
            }
            Named::Story(id) => {
                let next = also_withholds(tx, content, case_id).await?;
                self.stories.lift(tx, id, case_id, next).await?;
                still_next(tx, content, case_id, next).await?;
                self.story_removal_changed(tx, id).await?;
            }
            Named::Profile(_) => {
                if let Some(account) = &content.author {
                    self.profiles.lift(tx, account, case_id).await?;
                    self.lift_picture(tx, account, case_id).await?;
                }
            }
            Named::Page { of, id, .. } => {
                self.pages.of(*of).lift(tx, id, case_id).await?;
                self.lift_picture(tx, &AccountId::from_bytes(*id), case_id)
                    .await?;
            }
            Named::Request { id, .. } => {
                self.requests.lift_request(tx, id, case_id).await?;
                self.request_removal_changed(tx, id).await?;
            }
            Named::Messages(_) => {}
        }
        Ok(())
    }
}

/// The first case other than `case_id` that withholds the post or the story
/// `content`: by a removal that stands, or for a known picture that waits for a
/// person.
async fn also_withholds(
    conn: &mut PgConnection,
    content: &Content,
    case_id: [u8; 16],
) -> Result<Option<[u8; 16]>, Failure> {
    let next: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT c.case_id FROM moderation.cases c LEFT JOIN moderation.decisions d USING (case_id)
         WHERE c.kind = $1 AND c.content_id = $2 AND c.case_id <> $3
           AND (d.withheld
                    AND NOT EXISTS (SELECT FROM moderation.reversals r WHERE r.case_id = c.case_id)
                OR c.state = 'open'
                    AND EXISTS (SELECT FROM moderation.known_images k WHERE k.case_id = c.case_id))
         ORDER BY c.opened_at, c.case_id LIMIT 1",
    )
    .bind(content.named.kind().as_str())
    .bind(content.content_id().map(|id| id.to_bytes().to_vec()))
    .bind(&case_id[..])
    .fetch_optional(conn)
    .await?;
    next.map(id16).transpose()
}

/// Refuses with [`Failure::Busy`] if [`also_withholds`] does not name `next` any
/// more: the lift locked the content after the first look, and whoever opens or
/// decides such a case locks it before.
async fn still_next(
    conn: &mut PgConnection,
    content: &Content,
    case_id: [u8; 16],
    next: Option<[u8; 16]>,
) -> Result<(), Failure> {
    if also_withholds(conn, content, case_id).await? == next {
        Ok(())
    } else {
        Err(Failure::Busy)
    }
}

/// Decides the case `case_id` for `caller`: takes a topic or a place off a post, see
/// [`Restrictions::take_topic`], and refuses one that the post does not have
/// any more, so that nobody loses one that no moderator saw; marks a post or story as an
/// advertisement, see [`Restrictions::mark_as_ad`], and refuses one that cannot have the mark;
/// for a removal withholds the
/// content through `with`, and for one that withheld it and delists media
/// lists the media of the post or the story, then stores the decision, closes
/// the case and tells those it concerns, see [`record_decision`], and
/// appends its entries to the staff log, see [`log_decision`], on one
/// transaction. A removal that suspends the author or closes their account
/// does so on the same transaction, see [`sanction_author`], whether or not
/// it withheld anything. A removal of
/// content that is gone, of a story that ended and whose draft has no media, or of
/// fields of a profile that say other words by now stands as the case's decision
/// and withholds and lists nothing. A warning that delists lists the photos of the messages it
/// is about, and is refused when they have none. A comment, a profile, an
/// organisation and a request have no media, so `delist_media` on their cases is refused: a picture is refused for its page
/// alone, see [`ws_core::PagePictures::withhold`]. See [`refuse_fields`] for
/// the fields a removal names.
/// The reports in `unfounded` are marked, see [`mark`], and one that sets
/// reports aside has an entry of its own in the staff log. A removal lifts the
/// earlier marks of the same content, see [`lift_of_removed`]. If
/// the case is decided already, answers that decision when `caller` sent the
/// same one, and refuses with `case_closed` otherwise, changing nothing. Refuses
/// a decision that leaves an order of an authority [`unanswered`], so that nobody
/// closes a case without having seen the order that joined it. No action on
/// content the hub withholds for a known picture ([`super::hold`]) shows it again
/// and refutes the match. A removal of it says whether the match is right, and
/// refutes it if not, and shows the picture of a page again that it does not
/// name; if it is, the author reads nothing of the removal until
/// [`super::tell`], and nobody does while an authority forbids to tell of it: then
/// a removal does nothing to the author's account. Refuses with `case_changed` a decision of a case whose known
/// pictures are others than `known`, those the moderator had before them.
pub(crate) async fn decide(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    (decision, unfounded, known): (&Decision, &Marks, &BTreeSet<ContentId>),
) -> Result<Written<Decided>, Failure> {
    let mut tx = begin(pool).await?;
    // Read before the locks, and the author to tell again after them.
    let (content, started_by) = case_content(&mut tx, case_id).await?;
    refuse_outcome_family(started_by, &decision.ruling)?;
    refuse_delisting(&content, decision, "/delist_media")?;
    refuse_fields(&content, decision, "/fields")?;
    refuse_warning(&content, decision, "/outcome")?;
    // An appeal's case row comes first, so a repeat or a closed case answers
    // before anything is published; a report's after what the removal locks.
    let of_appeal = decision.ruling.is_appeal();
    let made = (decision, unfounded);
    if of_appeal && let Some(earlier) = lock_case(&mut tx, case_id, caller, made).await? {
        return Ok(Written::Existing(earlier));
    }
    refuse_match(!known.is_empty(), &content, decision)?;
    let mut nothing_to_do = None;
    let withheld = match (&decision.ruling, &content.named) {
        (Ruling::Removed(..), _) => {
            if !known.is_empty()
                && let Some(page) = content.page()
            {
                with.lift_picture(&mut tx, &page, case_id).await?;
            }
            with.withhold(&mut tx, &content, &decision.fields, case_id)
                .await?
        }
        (Ruling::TopicRemoved(_, topic), _) => {
            let taken = with.take_topic(&mut tx, &content, topic).await?;
            if taken.is_none() {
                nothing_to_do = Some((
                    "/topic",
                    "The post does not have this topic, or it is deleted or withheld. Read it \
                     again.",
                ));
            }
            taken.unwrap_or_default()
        }
        (Ruling::AreaRemoved(_, area), _) => {
            let taken = with.take_area(&mut tx, &content, area).await?;
            if taken.is_none() {
                nothing_to_do = Some((
                    "/area",
                    "The post is not about this place, or it is deleted or withheld. Read it \
                     again.",
                ));
            }
            taken.unwrap_or_default()
        }
        (Ruling::MarkedAsAd, _) => {
            let marked = with.mark_as_ad(&mut tx, &content, true).await?;
            if marked.is_none() {
                nothing_to_do = Some((
                    "/outcome",
                    "The content is gone, withheld or over, or it has the mark or its author's \
                     label. Read it again.",
                ));
            }
            marked.unwrap_or_default()
        }
        // No device gives a message back.
        (Ruling::Warned(..), _) => Withheld::default(),
        (Ruling::NoAction(_), _) => {
            if !known.is_empty() {
                with.lift(&mut tx, &content, case_id).await?;
            }
            Withheld::default()
        }
        (
            Ruling::AppealUpheld,
            Named::Comment {
                comment_id,
                post_id,
            },
        ) => {
            publish_appealed(&mut tx, with, content.author, post_id, comment_id).await?;
            Withheld::default()
        }
        (Ruling::AppealRejected, Named::Comment { comment_id, .. }) => {
            with.comments
                .set_appeal(&mut tx, comment_id, "rejected")
                .await?;
            Withheld::default()
        }
        (
            Ruling::AppealUpheld | Ruling::AppealRejected,
            Named::Post(_)
            | Named::Story(_)
            | Named::Profile(_)
            | Named::Page { .. }
            | Named::Request { .. }
            | Named::Messages(_),
        ) => return Err(Failure::Internal("an appeal case names no comment")),
    };
    // Listed with the decision, so the list holds the media if and only if
    // the decision commits.
    let mut delisted = decision.ruling.delists_media();
    if matches!(content.named, Named::Messages(_)) {
        delisted = delisted
            && messages::delist(&mut tx, with.attachments, case_id, &decision.messages).await?;
    } else {
        delisted = delisted && withheld.any;
        if delisted && let Some(id) = content.content_id() {
            with.delisting.delist_media(&mut tx, &id).await?;
        }
    }
    if !of_appeal && let Some(earlier) = lock_case(&mut tx, case_id, caller, made).await? {
        return Ok(Written::Existing(earlier));
    }
    // A match that joins the case has its row first, or finds it closed.
    let held = matched(&mut tx, case_id).await?;
    let ids: BTreeSet<_> = held.iter().map(|image| image.content_id).collect();
    if ids != *known {
        return Err(Failure::refuse(
            Code::CaseChanged,
            "The case has other known pictures than the decision names. Read it again.",
        ));
    }
    if !held.is_empty() && decision.matched != Some(true) {
        refute(&mut tx, with, case_id, &held).await?;
    }
    // An order that joins the case has its row first, or finds it closed.
    if let Some((pointer, detail)) = unanswered(&mut tx, case_id, caller, &decision.ruling).await? {
        return Err(Failure::invalid_decision(pointer, detail));
    }
    // A suspension says why at once, and an upload of media on the delist list is
    // refused with the reason.
    let telling = match decision.ruling.sanction() {
        Some(Sanction::Suspend(_)) => Some("/suspend_until"),
        Some(Sanction::Close(_)) => Some("/close_account"),
        None => decision.ruling.delists_media().then_some("/delist_media"),
    };
    if let Some(pointer) = telling
        && silence(&mut tx, case_id).await?.is_some()
    {
        let detail = "An authority forbids to tell the author, who would notice a measure against \
                      their account or their media. Decide about the content alone.";
        return Err(Failure::invalid_decision(pointer, detail));
    }
    // Only now, since a repeat finds the topic or the place gone or the mark there too.
    if let Some((pointer, detail)) = nothing_to_do {
        return Err(Failure::invalid_decision(pointer, detail));
    }
    mark(&mut tx, case_id, unfounded).await?;
    // Who reported it before would read that. [`super::tell`] does it then.
    if let Ruling::Removed(..) | Ruling::Warned(..) = decision.ruling
        && silence(&mut tx, case_id).await?.is_none()
    {
        lift_of_removed(&mut tx, &case_id).await?;
    }
    messages::at_fault(&mut tx, case_id, &decision.messages, "/messages").await?;
    if matches!(content.named, Named::Messages(_)) && delisted != decision.ruling.delists_media() {
        return Err(messages::nothing_to_delist("/delist_media"));
    }
    let decided_at = record_decision(
        &mut tx, with, caller, case_id, &content, decision, &withheld,
    )
    .await?;
    let sanction = decision.ruling.sanction();
    let mut counted_removals = None;
    if let Ruling::Removed(basis, Some(sanction)) | Ruling::Warned(basis, Some(sanction)) =
        &decision.ruling
    {
        counted_removals =
            sanction_author(&mut tx, with, case_id, basis, &decision.fields, *sanction).await?;
    }
    let made = Made {
        case_id,
        delisted,
        sanction,
        fields: withheld.fields.clone(),
    };
    log_decision(&mut tx, log, caller, &made).await?;
    if unfounded.values().any(|m| *m == UnfoundedMeasure::SetAside) {
        let entry = StaffLogEntry {
            action: StaffAction::ReportsSetAside,
            resource: StaffResource::Case(case_id),
        };
        log.append(&mut tx, caller, entry).await?;
    }
    let (untold_until, silent) = untold(&mut tx, case_id).await?;
    tx.commit().await?;
    Ok(Written::New(Decided {
        decision: decision.clone(),
        withheld,
        counted_removals,
        suspension_end: None,
        started_by,
        automated: false,
        reach: Reach::Platform,
        ends_at: None,
        staff: caller.staff(),
        decided_at,
        untold_until,
        silent,
        fell_at: None,
        taken_back: None,
    }))
}

/// The shortest and the longest suspension, in seconds. One shorter than a
/// day can end before its account read why. The longest is the 184 days in
/// which a decision can be contested: one that outlasts them would be a
/// closed account by another name, which is a decision of its own.
const SUSPENSION_SECS: std::ops::RangeInclusive<u64> = 86_400..=184 * 86_400;

/// Suspends the author of the case `case_id` or closes their account, as
/// `sanction` says, and publishes [`AccountSuspended`], after everything else
/// the decision locks but the staff log. Refuses an end outside [`SUSPENSION_SECS`] from the hub clock
/// and an author whose account is gone. What the measure needs of the
/// author's [`earlier`] decisions depends on what the removal rests on:
/// suspending needs a [`Footing`], or refuses with `no_prior_warning` for
/// illegal content and `no_repeated_breaches` for a breach of the guidelines,
/// and stores and returns how many removals counted if it rests on them;
/// closing [`Closing::AfterSuspension`] an earlier suspension, or refuses with
/// `no_prior_suspension`; and [`Closing::Grave`] nothing. The author's open
/// complaints and the account are locked before that look, so a reversal of
/// the earlier decision, or a moderator's end of its suspension, commits first
/// and counts, or waits.
async fn sanction_author(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    basis: &Basis,
    fields: &[ProfileField],
    sanction: Sanction,
) -> Result<Option<i32>, Failure> {
    let now = with.directory.peek_hub_clock(tx).await?;
    let (pointer, ends_at) = match sanction {
        Sanction::Suspend(until) => {
            let ends_at = UnixTime::from_secs(u64::try_from(until).unwrap_or(0));
            if !SUSPENSION_SECS.contains(&ends_at.as_secs().saturating_sub(now.as_secs())) {
                return Err(Failure::invalid_decision(
                    "/suspend_until",
                    "A suspension ends 1 to 184 days from now.",
                ));
            }
            ("/suspend_until", Some(ends_at))
        }
        Sanction::Close(_) => ("/close_account", None),
    };
    sqlx::query(
        "SELECT 1 FROM moderation.complaints k JOIN moderation.cases w USING (case_id)
         WHERE w.author = (SELECT author FROM moderation.cases WHERE case_id = $1)
           AND k.party = 'author' AND k.state = 'open'
         ORDER BY k.complaint_id FOR SHARE OF k",
    )
    .bind(&case_id[..])
    .execute(&mut **tx)
    .await?;
    // The author as the row names them, which the decision locked.
    let stored: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT author FROM moderation.cases WHERE case_id = $1")
            .bind(&case_id[..])
            .fetch_one(&mut **tx)
            .await?;
    let gone = || {
        let detail = "The case names no person's account to suspend or close: the author's is \
                      gone, or this is a page or by an organisation.";
        Failure::invalid_decision(pointer, detail)
    };
    let account = author(stored)?.ok_or_else(gone)?;
    let suspension = with.suspension;
    if !suspension.suspend(tx, &account, case_id, ends_at).await? {
        return Err(gone());
    }
    let earlier = earlier(tx, case_id).await?;
    let mut counted = None;
    let ground = match basis {
        Basis::Illegal { .. } => Ground::Illegal,
        Basis::Guideline(_) => Ground::Guideline,
    };
    match (sanction, earlier.suspension(ground, fields)) {
        (Sanction::Suspend(_), None) if ground == Ground::Illegal => {
            return Err(Failure::refuse(
                Code::NoPriorWarning,
                "Neither an earlier removal of illegal content that stands nor two earlier removals \
                 that count warned this author before they sent this content. Decide without a \
                 suspension: that is the warning.",
            ));
        }
        (Sanction::Suspend(_), None) => {
            return Err(Failure::refuse(
                Code::NoRepeatedBreaches,
                "A breach of the guidelines suspends only an author with two earlier removals of \
                 the last 184 days that stand and were decided before the case opened. What the \
                 second took, and what this case is about, must have been sent after the removal \
                 before it. A warning for messages counts as a removal. Decide without a \
                 suspension.",
            ));
        }
        (Sanction::Suspend(_), Some(Footing::Repeated(count))) => {
            let removals = i32::try_from(count)
                .map_err(|_| Failure::Internal("too many removals to count"))?;
            counted = Some(removals);
        }
        (Sanction::Close(Closing::AfterSuspension), _)
            if !names(&earlier.after_suspension, fields) =>
        {
            return Err(Failure::refuse(
                Code::NoPriorSuspension,
                "No earlier suspension that stands, not ended early by a moderator, began before the author sent this content. \
                 Suspend the author, or close the account as grave if illegal content is so \
                 grave that no warning is due.",
            ));
        }
        (Sanction::Suspend(_), Some(Footing::IllegalRemoval)) | (Sanction::Close(_), _) => {}
    }
    if counted.is_some() {
        sqlx::query("UPDATE moderation.decisions SET counted_removals = $2 WHERE case_id = $1")
            .bind(&case_id[..])
            .bind(counted)
            .execute(&mut **tx)
            .await?;
    }
    let event = AccountSuspended {
        case_id: hex(&case_id),
        account: hex(account.as_bytes()),
        closed: ends_at.is_none(),
    };
    ws_core::publish(tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    with.directory.hub_clock_at_least(tx, now).await?;
    Ok(counted)
}

/// Locks the row of `case_id`. Answers its decision if `caller` made the
/// same one before, `None` while the case is open, and refuses any other
/// decision of a closed case with `case_closed`.
async fn lock_case(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    caller: StaffCaller,
    (decision, unfounded): (&Decision, &Marks),
) -> Result<Option<Decided>, Failure> {
    sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .execute(&mut *conn)
        .await?;
    let Some(earlier) = decision_of(conn, case_id).await? else {
        return Ok(None);
    };
    if earlier.staff == caller.staff()
        && earlier.decision == *decision
        && marks_of(conn, case_id).await? == *unfounded
    {
        return Ok(Some(earlier));
    }
    Err(Failure::refuse(
        Code::CaseClosed,
        "A moderator decided this case before, and it is closed.",
    ))
}

/// Publishes the comment of an upheld appeal, or refuses with
/// `cannot_publish` when the comment, its post or an account is gone, a
/// block stands between its writer and the post's author, or comments are
/// closed for the post. The answer does not name a block.
async fn publish_appealed(
    conn: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    writer: Option<AccountId>,
    post_id: &ContentId,
    comment_id: &ContentId,
) -> Result<(), Failure> {
    let post_author = with.posts.lock_post(conn, post_id, writer.as_ref()).await?;
    let held = match (writer, post_author) {
        (Some(writer), Some(post_author)) => {
            !with
                .standing
                .lock_standing(conn, &[writer, post_author])
                .await?
                .contains(&Standing::Deleted)
                && !with
                    .blocks
                    .lock_blocked_between(conn, &writer, &post_author)
                    .await?
                    .contains(&true)
        }
        (None, _) | (_, None) => false,
    };
    if !held {
        return Err(Failure::refuse(
            Code::CannotPublish,
            "The comment cannot be published now: the post is not public now or gone, \
             an account is gone, or the writer can no longer comment there. Reject \
             the appeal, or decide later if the post may come back.",
        ));
    }
    let published = with
        .comments
        .publish_on_appeal(conn, comment_id, post_id, with.state)
        .await?;
    if !published {
        return Err(Failure::refuse(
            Code::CannotPublish,
            "The comment can no longer be published: it was deleted, \
             replaced, or the post takes no comments of its writer now. \
             Reject the appeal instead.",
        ));
    }
    Ok(())
}

/// Refuses an outcome that belongs to the wrong family of case.
fn refuse_outcome_family(started_by: StartedBy, ruling: &Ruling) -> Result<(), Failure> {
    let appeal_outcome = ruling.is_appeal();
    let appeal_case = started_by == StartedBy::Appeal;
    if appeal_case && !appeal_outcome {
        return Err(Failure::invalid_decision(
            "/outcome",
            "An appeal case takes appeal_upheld or appeal_rejected, not the \
             outcomes of a report case.",
        ));
    }
    if !appeal_case && appeal_outcome {
        return Err(Failure::invalid_decision(
            "/outcome",
            "A report case takes no_action, removed, topic_removed, area_removed, marked_as_ad \
             or warned, not the outcomes of an appeal case.",
        ));
    }
    Ok(())
}

/// Refuses a removal of a comment, a profile, an organisation or a request that
/// delists media, at `pointer`: none of them has any.
pub(super) fn refuse_delisting(
    content: &Content,
    decision: &Decision,
    pointer: &'static str,
) -> Result<(), Failure> {
    match content.named {
        Named::Comment { .. } | Named::Profile(_) | Named::Page { .. } | Named::Request { .. }
            if decision.ruling.delists_media() =>
        {
            Err(Failure::invalid_decision(
                pointer,
                "Only a post, a story or a message has media to delist.",
            ))
        }
        Named::Comment { .. }
        | Named::Post(_)
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => Ok(()),
    }
}

/// Refuses, at `pointer`, a removal of a profile that names no field or one the
/// profile does not have, a removal of a page that names another field than the
/// picture the page has, and any other decision that names a field.
pub(super) fn refuse_fields(
    content: &Content,
    decision: &Decision,
    pointer: &'static str,
) -> Result<(), Failure> {
    let removal = matches!(decision.ruling, Ruling::Removed(..));
    let missing = |words: &ProfileWords| {
        decision.fields.iter().any(|field| match field {
            ProfileField::Picture => content.picture.is_none(),
            field => words.of(*field).is_none(),
        })
    };
    let detail = match (&content.named, decision.fields.as_slice()) {
        (Named::Profile(_), []) if removal => {
            "A removal of a profile names the handle, the display name, the bio, the goal, the \
             links, the title, the legal notice or the picture."
        }
        (Named::Profile(_), _) if removal && content.words().is_some_and(missing) => {
            "The profile this case is about does not have this field."
        }
        (Named::Profile(_), _) if removal => return Ok(()),
        (_, []) => return Ok(()),
        (Named::Page { .. }, [ProfileField::Picture]) if removal => match content.picture {
            Some(_) => return Ok(()),
            None => "The page this case is about does not have a picture.",
        },
        (Named::Page { .. }, _) if removal => {
            "A removal of a page names the picture, or nothing for the whole page."
        }
        _ => "Only a removal of a profile or a page names fields.",
    };
    Err(Failure::invalid_decision(pointer, detail))
}

/// Refuses, at `pointer`, a removal in a case of messages, of which the hub
/// holds none that it could withhold, and a warning in any other.
pub(super) fn refuse_warning(
    content: &Content,
    decision: &Decision,
    pointer: &'static str,
) -> Result<(), Failure> {
    let detail = match (&content.named, &decision.ruling) {
        (Named::Messages(_), Ruling::Removed(..)) => {
            "The hub cannot remove a message from a conversation: warn its author."
        }
        (
            Named::Post(_)
            | Named::Comment { .. }
            | Named::Story(_)
            | Named::Profile(_)
            | Named::Page { .. }
            | Named::Request { .. },
            Ruling::Warned(..),
        ) => "Only a case of messages is decided with a warning.",
        _ => return Ok(()),
    };
    Err(Failure::invalid_decision(pointer, detail))
}

/// Stores `decision` of the case `case_id`, whose row the caller locked, and
/// closes the case. Publishes what became of the content for its author, whose
/// account the case still names, or for whom `withheld` names of a page, and
/// [`ReportDecided`] for each report that still names its reporter. A removal of
/// a known picture and one that an authority forbids to tell of tell the author
/// later, and the second the reporters too ([`super::tell`]). Keeps what a removal
/// as terrorist content removes, see [`preserve`].
/// Returns when the hub recorded it: the latest of the database's clock, the
/// hub clock, by which the modules time posts, comments and stories, and the
/// last change of the author's profile, which has a clock of its own. So
/// nothing sent before it seems to come after it. A decision of a case and a
/// removal on a complaint's reversal share it.
pub(super) async fn record_decision(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    caller: StaffCaller,
    case_id: [u8; 16],
    content: &Content,
    decision: &Decision,
    withheld: &Withheld,
) -> Result<i64, Failure> {
    let hub_clock = with.directory.peek_hub_clock(tx).await?.as_secs();
    let profile_at = match &content.author {
        Some(author) => with.profiles.sent_at(tx, author).await?,
        None => None,
    };
    let (outcome, ground, law, rule) = decision.ruling.columns();
    let (suspended_until, closed) = decision.ruling.sanction_columns();
    let silenced = outcome == Outcome::Removed && silence(tx, case_id).await?.is_some();
    let (decided_at, untold, silent): (i64, bool, bool) = sqlx::query_as(
        "INSERT INTO moderation.decisions
             (case_id, outcome, ground, law, rule, explanation, started_by, automated, reach,
              staff, decided_at, delist_media, withheld, suspended_until, fields,
              withheld_fields, closed, owners, terrorist, not_followed, matched, topic, messages,
              area, silent)
         VALUES ($1, $2, $3, $4, $5, $6,
                 (SELECT started_by FROM moderation.cases WHERE case_id = $1), false, $7, $8,
                 greatest($15, $16, floor(extract(epoch FROM now()))::bigint), $9, $10, $11,
                 $12, $13, $14, $17, $18, $19, $20, $21, $22, $23, $24)
         RETURNING decided_at, untold, silent",
    )
    .bind(&case_id[..])
    .bind(outcome.as_str())
    .bind(ground.map(Ground::as_str))
    .bind(law)
    .bind(rule.map(Category::as_str))
    .bind(&decision.explanation)
    .bind(Reach::Platform.as_str())
    .bind(&caller.staff().as_bytes()[..])
    .bind(decision.ruling.delists_media())
    .bind(withheld.any)
    .bind(suspended_until)
    .bind(field_names(&decision.fields))
    .bind(field_names(&withheld.fields))
    .bind(closed.map(Closing::as_str))
    .bind(i64::try_from(hub_clock).map_err(|_| Failure::Internal("the hub clock is no time"))?)
    .bind(profile_at)
    .bind(account_ids(&withheld.owners))
    .bind(decision.ruling.terrorist())
    .bind(decision.ruling.not_followed().map(NotFollowed::as_str))
    .bind(decision.matched)
    .bind(decision.ruling.topic())
    .bind(&decision.messages)
    .bind(decision.ruling.area())
    .bind(silenced)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE moderation.ordered n SET rests = true FROM moderation.orders o
         WHERE n.case_id = $1 AND o.order_id = n.order_id AND o.holds",
    )
    .bind(&case_id[..])
    .execute(&mut **tx)
    .await?;
    if decision.ruling.terrorist() || decision.matched == Some(true) {
        preserve(tx, with, case_id, content, decided_at).await?;
    }
    // The author as the locked row names them: an account deletion may have
    // taken them off since `content` was read.
    let stored: Option<Vec<u8>> = sqlx::query_scalar(
        "UPDATE moderation.cases SET state = $2 WHERE case_id = $1 RETURNING author",
    )
    .bind(&case_id[..])
    .bind(CaseState::Closed.as_str())
    .fetch_one(&mut **tx)
    .await?;
    let account = author(stored)?.map(|author| hex(author.as_bytes()));
    let id = hex(&case_id);
    let published = match (&decision.ruling, account) {
        (Ruling::Removed(..), account) if withheld.any => {
            let removal = Removal {
                case_id,
                content,
                // They read nothing of it yet, see [`super::tell`].
                account: account.filter(|_| !untold),
                told: if untold { &[] } else { &withheld.told },
                picture_alone: !withheld.fields.is_empty(),
                delists: decision.ruling.delists_media(),
            };
            publish_removal(tx, removal).await?;
            Ok(())
        }
        (Ruling::TopicRemoved(..), Some(account)) => {
            let event = PostTopicRemoved {
                case_id: id,
                account,
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        (Ruling::AreaRemoved(..), Some(account)) => {
            let event = PostAreaRemoved {
                case_id: id,
                account,
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        (Ruling::MarkedAsAd, Some(account)) => {
            let event = MarkedAsAd {
                case_id: id,
                account,
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        (Ruling::Warned(..), Some(account)) => {
            let event = MessagesWarned {
                case_id: id,
                account,
                delist_media: decision.ruling.delists_media(),
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        _ => Ok(()),
    };
    published.map_err(|_| Failure::Internal("publishing an event failed"))?;
    if !silent {
        tell_reporters(tx, case_id).await?;
    }
    Ok(decided_at)
}

/// Publishes [`ReportDecided`] for each report of the case `case_id` that
/// still names its reporter, one event per report. The report rows are
/// locked shared, so `moderation.unlink_reporter`, which an account's
/// erasure waits for, either took the account off first or waits for this
/// transaction, and the erasure sees the event.
pub(super) async fn tell_reporters(
    tx: &mut Transaction<'static, Postgres>,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let reports: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT report_id, reporter FROM moderation.reports
         WHERE case_id = $1 AND reporter IS NOT NULL ORDER BY report_id FOR SHARE",
    )
    .bind(&case_id[..])
    .fetch_all(&mut **tx)
    .await?;
    let events: Vec<ReportDecided> = reports
        .iter()
        .map(|(report_id, reporter)| ReportDecided {
            report_id: hex(report_id),
            reporter: hex(reporter),
        })
        .collect();
    ws_core::publish_all(tx, &events)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    Ok(())
}

/// A decision made now, as the staff log tells of it.
pub(super) struct Made {
    pub(super) case_id: [u8; 16],
    /// Whether it delists the media of content it withheld, or photos of
    /// messages.
    pub(super) delisted: bool,
    /// What it did to the author's account.
    pub(super) sanction: Option<Sanction>,
    /// The fields of a profile it withheld, or the picture of a page.
    pub(super) fields: Vec<ProfileField>,
}

/// Appends the entry `case_decide` of the decision `made` to the staff log,
/// and after it one for each delisting, suspension, closing and withheld field
/// of a profile or picture of a page: entries of their own, so an auditor can count the delistings,
/// which cannot be undone, the suspensions and the closings, and sees which
/// field is gone.
pub(super) async fn log_decision(
    tx: &mut Transaction<'static, Postgres>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    made: &Made,
) -> Result<(), Failure> {
    let withheld = |field| made.fields.contains(&field);
    let actions = [
        (true, StaffAction::CaseDecide),
        (made.delisted, StaffAction::MediaDelist),
        (
            matches!(made.sanction, Some(Sanction::Suspend(_))),
            StaffAction::AccountSuspend,
        ),
        (
            made.sanction == Some(Sanction::Close(Closing::AfterSuspension)),
            StaffAction::AccountClose,
        ),
        (
            made.sanction == Some(Sanction::Close(Closing::Grave)),
            StaffAction::AccountCloseGrave,
        ),
        (withheld(ProfileField::Handle), StaffAction::HandleRemove),
        (
            withheld(ProfileField::DisplayName),
            StaffAction::DisplayNameRemove,
        ),
        (withheld(ProfileField::Bio), StaffAction::BioRemove),
        (withheld(ProfileField::Goal), StaffAction::GoalRemove),
        (withheld(ProfileField::Links), StaffAction::LinksRemove),
        (withheld(ProfileField::Title), StaffAction::TitleRemove),
        (
            withheld(ProfileField::LegalNotice),
            StaffAction::LegalNoticeRemove,
        ),
        (withheld(ProfileField::Picture), StaffAction::PictureRemove),
    ];
    for (_, action) in actions.into_iter().filter(|(taken, _)| *taken) {
        let entry = StaffLogEntry {
            action,
            resource: StaffResource::Case(made.case_id),
        };
        log.append(tx, caller, entry).await?;
    }
    Ok(())
}
