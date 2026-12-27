//! The figures a sender attaches to a request: the hub takes them once, in the
//! transaction that stores the request, and nothing changes them afterwards.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::AppState;
use ws_protocol::{AccountId, ContentId};

use crate::error::{Code, Failure};
use crate::store::Others;

/// The most posts whose figures go with one request.
const POSTS_MAX: usize = 3;

/// Which figures the caller attaches to a request.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct RequestFiguresInput {
    /// Whether to attach how many accounts follow the caller.
    #[serde(default)]
    pub followers: bool,
    /// Up to 3 posts of the caller that everyone reads, each once. How often
    /// each was liked and viewed goes with the request.
    #[serde(default)]
    pub post_ids: Vec<String>,
}

/// The figures of the side that sent the request, as they were when it did. The
/// hub wrote them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RequestFigures {
    /// How many accounts followed it. Absent if it did not attach that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followers: Option<u64>,
    /// The posts it chose, in its order.
    pub posts: Vec<PostFigures>,
}

/// How often one post was liked and viewed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostFigures {
    /// The post, 66 lowercase hex digits. Its author may have deleted it since.
    pub post_id: String,
    /// How many accounts liked it.
    pub likes: u64,
    /// How often it was viewed.
    pub views: u64,
}

/// What a sender chose, checked for its form.
pub(crate) struct Chosen {
    followers: bool,
    posts: Vec<ContentId>,
}

impl RequestFiguresInput {
    /// The choice, or `None` if it holds nothing.
    pub(crate) fn chosen(&self) -> Result<Option<Chosen>, Failure> {
        let malformed = || {
            Failure::refuse(
                Code::Malformed,
                "post_ids holds up to 3 post ids of 66 lowercase hex digits, each once.",
            )
        };
        if self.post_ids.len() > POSTS_MAX {
            return Err(malformed());
        }
        let mut posts = Vec::new();
        for id in &self.post_ids {
            let post = ContentId::from_text(id).map_err(|_| malformed())?;
            if posts.contains(&post) {
                return Err(malformed());
            }
            posts.push(post);
        }
        let followers = self.followers;
        Ok((followers || !posts.is_empty()).then_some(Chosen { followers, posts }))
    }
}

/// The figures of `sender` that it chose, as they are now.
pub(crate) async fn take(
    state: &AppState,
    conn: &mut PgConnection,
    sender: &AccountId,
    chosen: &Chosen,
) -> Result<RequestFigures, Failure> {
    let graph = Others::of(state)?.graph;
    let published = state
        .published_posts()
        .ok_or(Failure::Internal("the app has no published posts"))?;
    let ids = &chosen.posts;
    let followers = if chosen.followers {
        Some(graph.follower_count(conn, sender).await?)
    } else {
        None
    };
    let accounts = published.post_accounts(conn, ids, None).await?;
    if ids.iter().any(|post| !accounts.contains(&(*post, *sender))) {
        return Err(Failure::refuse(
            Code::PostNotFound,
            "One of post_ids is no post of the caller that everyone reads.",
        ));
    }
    let likes = graph.like_totals(conn, sender, ids).await?;
    let views = published.post_views(conn, sender, ids).await?;
    // A post that nobody liked or viewed has no number.
    let of = |numbers: &[(ContentId, u64)], post| {
        let number = numbers.iter().find(|(id, _)| id == post);
        number.map_or(0, |(_, number)| *number)
    };
    let posts = ids.iter().map(|post| PostFigures {
        post_id: post.to_text(),
        likes: of(&likes, post),
        views: of(&views, post),
    });
    Ok(RequestFigures {
        followers,
        posts: posts.collect(),
    })
}
