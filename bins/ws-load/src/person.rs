//! One person with the app open, and what they do.

use std::collections::BTreeSet;
use std::num::{NonZeroU16, NonZeroU32};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{StreamExt as _, stream};
use http_body_util::Full;
use hyper::Request;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::comment::Comment;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::identity::{DeviceCertificate, HttpRequest, RequestSignature};
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post, TextBlock, VideoBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId};

use crate::Fault;
use crate::hub::{Hub, base64, hex, now, unbase64, unhex};

/// What a person does: its name, how often in an hour with the app open, and
/// what it reads. The numbers are assumptions: docs/load-tests.md says why
/// each.
pub(crate) type Act = (&'static str, f64, &'static [&'static str]);

pub(crate) const MIX: [Act; 14] = [
    ("feed", 40.0, &["signed GET /posts/feed"]),
    ("explore", 20.0, &["GET /posts/explore"]),
    (
        "post",
        15.0,
        &["GET /posts/{post}", "GET /comments/by-post/{post}"],
    ),
    ("profile", 8.0, PROFILE),
    ("stories", 6.0, &["signed GET /stories/following"]),
    (
        "notices",
        6.0,
        &["signed GET /notifications/mine", "signed GET /social/me"],
    ),
    ("search", 2.0, &["GET /profiles/search?q=person%20{number}"]),
    // One in ten has a chat open and asks every 5 seconds, the others never.
    ("messages", 72.0, &["signed GET /messaging/queue"]),
    ("video", 4.0, &["GET /posts/{video}"]),
    ("like", 10.0, &[]),
    ("comment", 1.0, &[]),
    ("text", 0.3, &[]),
    ("photo", 0.3, &[]),
    ("sign up", 0.05, &[]),
];

const PROFILE: &[&str] = &[
    "GET /profiles/by-account/{account}",
    "GET /posts/by-account/{account}",
    "GET /stories/by-account/{account}",
    "signed GET /social/following/{account}",
];

/// The accounts and the video that `fill` wrote.
pub struct World {
    pub(crate) accounts: u32,
    /// What the keys of the accounts come from, random for each fill.
    pub(crate) seed: Vec<u8>,
    /// A post with a video, and what a player loads of it.
    pub(crate) video: (String, Vec<String>),
}

impl World {
    fn derive(&self, what: &str, index: u32) -> [u8; 32] {
        let named = [&self.seed, what.as_bytes(), &index.to_be_bytes()].concat();
        let mut digest = [0; 32];
        digest.copy_from_slice(&ContentId::of(&named).to_bytes()[1..]);
        digest
    }

    pub fn account(&self, index: u32) -> AccountId {
        let mut id = [0; 16];
        id.copy_from_slice(&self.derive("account", index)[..16]);
        AccountId::from_bytes(id)
    }

    /// The key of the account's device, or with ML-DSA-87 its root key.
    pub fn key(&self, algorithm: SignatureAlgorithm, index: u32) -> SigningKey {
        SigningKey::from_random_seed(algorithm, &self.derive(&format!("{algorithm:?}"), index))
    }
}

pub(crate) struct Person {
    hub: Arc<Hub>,
    pub account: AccountId,
    key: SigningKey,
    /// The address the hub counts this person's requests under.
    address: String,
    /// The posts of the last page.
    page: Vec<String>,
    /// The routes that showed this person a post, a photo or a piece.
    seen: BTreeSet<&'static str>,
    dice: u64,
}

impl Person {
    fn new(hub: &Arc<Hub>, account: AccountId, key: SigningKey, index: u32) -> Self {
        // 198.18.0.0/15 is kept for measurements like this (RFC 2544).
        let [_, high, middle, low] = index.to_be_bytes();
        Self {
            hub: Arc::clone(hub),
            account,
            key,
            address: format!("198.{}.{middle}.{low}", 18 + (high & 1)),
            page: Vec::new(),
            seen: BTreeSet::new(),
            dice: u64::from(index),
        }
    }

    pub fn of(hub: &Arc<Hub>, world: &World, index: u32) -> Self {
        let key = world.key(SignatureAlgorithm::MlDsa65, index);
        Self::new(hub, world.account(index), key, index)
    }

    /// Creates an account, as the app does.
    pub async fn sign_up(hub: &Arc<Hub>, index: u32) -> Result<Self, Fault> {
        let (person, root) = Self::reserve(hub, index).await?;
        person.enrol(&root).await
    }

    /// Asks for an account id, and answers who will have it, with the root key.
    pub async fn reserve(hub: &Arc<Hub>, index: u32) -> Result<(Self, SigningKey), Fault> {
        let root = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
        let key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
        let mut person = Self::new(hub, AccountId::from_bytes([0; 16]), key, index);
        let asked = json!({"root_key": base64(root.verifying_key().as_bytes())}).to_string();
        let made = person
            .ask("POST /identity/reservations", "", &asked)
            .await?;
        let id = made["account"].as_str().ok_or("no account id")?;
        person.account = AccountId::from_bytes(unhex(id)?.try_into().map_err(|_| "no account id")?);
        Ok((person, root))
    }

    /// Creates the account whose id `reserve` got.
    pub async fn enrol(self, root: &SigningKey) -> Result<Self, Fault> {
        let id = hex(self.account.as_bytes());
        let device = self.key.verifying_key();
        let certificate = DeviceCertificate::new(self.account, device, now())?.sign(root)?;
        let body = json!({"account": id, "certificate": base64(certificate.as_bytes())});
        let route = "signed POST /identity/accounts";
        self.ask(route, "", &body.to_string()).await?;
        let handle = format!("new{}", &id[20..]);
        let body = json!({"handle": handle, "display_name": "New", "bio": null});
        let route = "signed PUT /profiles/me";
        self.ask(route, "", &body.to_string()).await?;
        Ok(self)
    }

    /// An even number from 0 to 1.
    pub fn roll(&mut self) -> f64 {
        // SplitMix64.
        self.dice = self.dice.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.dice;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Somebody to look at: a few are popular, as `fill.sql` made them.
    fn somebody(&mut self, world: &World) -> u32 {
        (f64::from(world.accounts) * self.roll().powi(2)) as u32
    }

    pub async fn act(&mut self, world: &World, (name, _, reads): Act) -> Result<(), Fault> {
        let number = self.somebody(world);
        for route in reads {
            let what = match route.split_once('{') {
                Some((_, "account}")) => hex(world.account(number).as_bytes()),
                Some((_, "post}")) => self.a_post(world).await?,
                Some((_, "video}")) => world.video.0.clone(),
                _ => number.to_string(),
            };
            let answer = self.ask(route, &what, "").await?;
            if let Some(posts) = answer["posts"].as_array() {
                if !posts.is_empty() {
                    self.seen.insert(route);
                }
                self.show(world, posts).await?;
            }
        }
        match name {
            "video" => self.load("GET a piece of a video", &world.video.1).await?,
            "like" => {
                let (route, post) = (
                    "signed PUT /social/post-likes/{post}",
                    self.a_post(world).await?,
                );
                self.ask(route, &post, "").await?;
            }
            "comment" => {
                let post = self.a_post(world).await?;
                self.comment(&post).await?;
            }
            "text" => drop(self.post_text(6).await?),
            "photo" => drop(self.post_photo().await?),
            "sign up" => {
                let address = world.accounts + (self.roll() * 60_000.0) as u32;
                Self::sign_up(&self.hub, address).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Loads what a page of posts shows: the photos, the profiles of its authors,
    /// and the root key of each author the app does not know: one in ten, for
    /// people who used it before.
    async fn show(&mut self, world: &World, posts: &[Value]) -> Result<(), Fault> {
        let ids = posts.iter().filter_map(|post| post["post_id"].as_str());
        self.page = ids.map(str::to_owned).collect();
        let hints = posts
            .iter()
            .filter_map(|post| post["display_hints"].as_array());
        let photos = hints.flatten().filter_map(|hint| hint["original"].as_str());
        let photos: Vec<String> = photos.map(str::to_owned).collect();
        self.load("GET a photo", &photos).await?;
        // A copied post names the account of its template.
        let authors: BTreeSet<u32> = posts.iter().map(|_| self.somebody(world)).collect();
        let name = |author: &u32| format!("account={}", hex(world.account(*author).as_bytes()));
        let accounts: Vec<String> = authors.iter().map(name).collect();
        if !accounts.is_empty() {
            let route = "GET /profiles/by-account?{accounts}";
            self.ask(route, &accounts.join("&"), "").await?;
        }
        for _ in posts {
            if self.roll() < 0.1 {
                let author = self.somebody(world);
                let account = hex(world.account(author).as_bytes());
                let route = "GET /directory/accounts/{account}/root-key";
                self.ask(route, &account, "").await?;
            }
        }
        Ok(())
    }

    /// Loads objects from hosted storage, four at once as the app does.
    async fn load(&mut self, route: &'static str, objects: &[String]) -> Result<(), Fault> {
        if !objects.is_empty() {
            self.seen.insert(route);
        }
        let (hub, address) = (&self.hub, &self.address);
        let loads = stream::iter(objects.to_vec()).map(|object| async move {
            let request = Request::get(format!("/hosted-storage/v1/objects/{object}"));
            let request = request.header("x-forwarded-for", address);
            hub.send(route, request.body(Full::default())?).await
        });
        let done: Vec<_> = loads.buffer_unordered(4).collect().await;
        done.into_iter().try_for_each(|loaded| loaded.map(drop))
    }

    /// A post of the last page, or of Explore before there was one.
    async fn a_post(&mut self, world: &World) -> Result<String, Fault> {
        if self.page.is_empty() {
            let explore = self.ask("GET /posts/explore", "", "").await?;
            let posts = explore["posts"].as_array().ok_or("Explore without posts")?;
            self.show(world, posts).await?;
        }
        let at = (self.page.len() as f64 * self.roll()) as usize;
        Ok(self.page.get(at).ok_or("Explore is empty")?.clone())
    }

    pub async fn comment(&self, post: &str) -> Result<String, Fault> {
        let post = ContentId::from_text(post)?;
        let signed = Comment::new(self.account, post, now(), "What a view.")?.sign(&self.key)?;
        let route = "signed PUT /comments/{comment}";
        self.publish(route, "comment", signed.as_bytes()).await
    }

    pub async fn story(&self) -> Result<String, Fault> {
        let content = StoryContent::Text(TextBlock::new("Good morning.")?);
        let signed = Story::new(self.account, now(), content)?.sign(&self.key)?;
        let route = "signed PUT /stories/{story}";
        self.publish(route, "story", signed.as_bytes()).await
    }

    /// Posts `length` sentences and answers the post's id.
    pub async fn post_text(&self, length: usize) -> Result<String, Fault> {
        let words = "A walk by the river, and nobody else there. ".repeat(length);
        self.post(None, Block::Text(TextBlock::new(words.trim())?))
            .await
    }

    pub async fn post_photo(&mut self) -> Result<String, Fault> {
        let photo = self.noise(400, 400)?;
        let block = ImageBlock::new(ContentId::of(&photo), AspectRatio::Square, "Noise.")?;
        let manifest = self.upload(vec![(photo, MediaType::Png)]).await?;
        self.post(Some(manifest), Block::Image(block)).await
    }

    /// Posts the clean copy of `video` and answers the post's id.
    pub async fn post_video(&mut self, video: &[u8]) -> Result<String, Fault> {
        let mut copy = Vec::new();
        let made = ws_video::clean_copy(video, 600, &mut copy)?;
        let (wide, high) = (made.display_width, made.display_height);
        let poster = self.noise(wide, high)?;
        let side = |side: u32| NonZeroU16::try_from(u16::try_from(side)?).map_err(Fault::from);
        let size = [side(wide)?, side(high)?];
        let millis = made.duration_ticks * 1000 / u64::from(made.timescale);
        let millis = NonZeroU32::try_from(u32::try_from(millis)?)?;
        let ids = (ContentId::of(&copy), ContentId::of(&poster));
        let block = VideoBlock::new(ids.0, size, millis, Some(ids.1), "Noise.")?;
        let files = vec![(copy, MediaType::Mp4), (poster, MediaType::Png)];
        self.post(Some(self.upload(files).await?), Block::Video(block))
            .await
    }

    /// A picture that does not compress, so it weighs what a photo weighs.
    fn noise(&mut self, width: u32, height: u32) -> Result<Vec<u8>, Fault> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(png::ColorType::Rgb);
        let bytes = (0..width * height * 3).map(|_| (self.roll() * 256.0) as u8);
        let bytes: Vec<u8> = bytes.collect();
        encoder.write_header()?.write_image_data(&bytes)?;
        Ok(file)
    }

    /// Uploads `files` and answers the id of the manifest that names them.
    async fn upload(&self, files: Vec<(Vec<u8>, MediaType)>) -> Result<ContentId, Fault> {
        let mut entries = Vec::new();
        for (bytes, media_type) in files {
            let (id, size, role) = (ContentId::of(&bytes), bytes.len(), ObjectRole::Original);
            let asked = json!({"content_id": id.to_text(), "size": size,
                "media_type": media_type.code(), "role": role.code()});
            let route = "signed POST /media/grants";
            let grant = self.ask(route, "", &asked.to_string()).await?;
            let provider = grant["provider_id"].as_str().ok_or("no provider")?;
            let provider = unhex(provider)?.try_into().map_err(|_| "no provider")?;
            let header = encode_grant_header(&unbase64(&grant["grant"])?)?;
            let request = Request::post("/hosted-storage/v1/uploads")
                .header("x-forwarded-for", &self.address)
                .header(GRANT_HEADER, header)
                .header("content-type", "application/octet-stream");
            let request = request.body(Full::from(bytes))?;
            self.hub.send("POST an upload", request).await?;
            let providers = vec![ProviderId::from_bytes(provider)];
            let entry = ObjectEntry::new(id, size as u64, media_type, role, providers)?;
            entries.push(entry);
        }
        let manifest = Manifest::new(self.account, now(), entries)?.sign(&self.key)?;
        let route = "signed PUT /media/manifests/{manifest}";
        for _ in 0..15 {
            match self.publish(route, "manifest", manifest.as_bytes()).await {
                // The hub looks at a video in a job of its own.
                Err(fault) if fault.to_string().contains("scan_pending") => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Err(fault) => return Err(fault),
                Ok(_) => return Ok(ContentId::of(manifest.as_bytes())),
            }
        }
        Err("the hub did not look at the file in 30 seconds".into())
    }

    async fn post(&self, manifest: Option<ContentId>, block: Block) -> Result<String, Fault> {
        let signed = Post::new(self.account, now(), manifest, vec![block])?.sign(&self.key)?;
        let route = "signed PUT /posts/{post}";
        self.publish(route, "post", signed.as_bytes()).await
    }

    /// Puts what this person signed under its content id, and answers the id.
    async fn publish(
        &self,
        route: &'static str,
        name: &str,
        signed: &[u8],
    ) -> Result<String, Fault> {
        let id = ContentId::of(signed).to_text();
        let body = json!({name: base64(signed)}).to_string();
        self.ask(route, &id, &body).await?;
        Ok(id)
    }

    /// Sends one request to `route`, with `what` in place of its `{...}`, and
    /// signs it if the route says so.
    async fn ask(&self, route: &'static str, what: &str, body: &str) -> Result<Value, Fault> {
        let unsigned = route.trim_start_matches("signed ");
        let (method, target) = unsigned.split_once(' ').ok_or("a route without a method")?;
        let target = match (target.split_once('{'), target.split_once('}')) {
            (Some((before, _)), Some((_, after))) => format!("{before}{what}{after}"),
            _ => target.to_owned(),
        };
        let request = Request::builder().method(method).uri(&target);
        let mut request = request.header("x-forwarded-for", &self.address);
        if !body.is_empty() {
            request = request.header("content-type", "application/json");
        }
        if unsigned != route {
            let (path, query) = target.split_once('?').unwrap_or((&target, ""));
            let asked = HttpRequest::new(method, path, query, body.as_bytes());
            let audience = &self.hub.audience;
            let signature =
                RequestSignature::sign(&self.key, self.account, audience, &asked, now())?;
            request = request.header("whitespace-signature", signature.to_header_value());
        }
        let request = request.body(Full::from(body.to_owned()))?;
        let answer = self.hub.send(route, request).await?;
        let nothing = answer.is_empty().then_some(Value::Null);
        nothing.map_or_else(|| Ok(serde_json::from_slice(&answer)?), Ok)
    }
}

/// Has three people do each act of [`MIX`] once, and answers what `fill`
/// wrote.
///
/// # Errors
///
/// If `fill` did not fill the hub, or the hub refuses one of the acts, or
/// shows nobody a post in the feed, a photo or a piece of the video.
pub async fn rehearse(pool: &PgPool, hub: &Arc<Hub>) -> Result<World, Fault> {
    let world = World::load(pool).await?;
    let mut seen = BTreeSet::new();
    for act in MIX {
        for index in 1..4 {
            let mut person = Person::of(hub, &world, index * (world.accounts / 4));
            let done = person.act(&world, act).await;
            done.map_err(|fault| format!("{}: {fault}", act.0))?;
            seen.append(&mut person.seen);
        }
    }
    for wanted in [
        "signed GET /posts/feed",
        "GET a photo",
        "GET a piece of a video",
    ] {
        if !seen.contains(wanted) {
            return Err(format!("{wanted}: nobody got one").into());
        }
    }
    Ok(world)
}
