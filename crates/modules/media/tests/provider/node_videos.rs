//! Videos and files of sound on the storage node of their author: the hub
//! checks them at the hosted provider and sends them there.

use ws_media::convert_next_video;

use super::renditions::{ROOM, Service, smaller, start, video};
use super::*;

const CONFLICT: StatusCode = StatusCode::CONFLICT;

/// A world whose hub knows a service for smaller versions, and an account
/// with a node.
async fn connected(pool: PgPool) -> (World, Service, Creator) {
    let (mut world, service, quill) = start(pool, 20 * ROOM).await;
    world.site = world.site.with(service.servers.clone());
    world.connect_node(&quill).await;
    (world, service, quill)
}

/// The entry of `bytes` in a manifest that names the node.
fn there(bytes: &[u8], media_type: MediaType) -> Item {
    original(bytes, media_type).at(vec![node_id(1)])
}

impl World {
    /// Asks for a grant for a video or a file of sound, and uploads it.
    async fn upload_for_node(&self, creator: &Creator, bytes: &[u8], media_type: MediaType) {
        let (id, size) = (ContentId::of(bytes), u64::try_from(bytes.len()).unwrap());
        let grant = self
            .site
            .grant(creator.account, id, size, media_type.code(), 1);
        let grant = grant.await;
        let grant = grant.assert_status(StatusCode::OK);
        // It goes to the hub first, and the manifest names the node.
        assert_eq!(grant["provider_id"], hex(PROVIDER.as_bytes()));
        assert_eq!(grant["base_url"], BASE_URL);
        assert_eq!(grant["location_id"], hex(node_id(1).as_bytes()));
        assert_eq!(grant["own_node"], false);
        let grant = unb64(grant["grant"].as_str().unwrap());
        self.upload_with(&grant, bytes).await;
    }

    /// Uploads a video of `creator` and has it scanned.
    async fn scanned(&self, creator: &Creator, bytes: &[u8]) -> ContentId {
        self.upload_for_node(creator, bytes, MediaType::Mp4).await;
        let id = ContentId::of(bytes);
        self.video(creator, "PUT", id).await;
        self.scan().await;
        id
    }

    /// Uploads the video `bytes`, and registers a manifest of it at the node.
    async fn video_on_node(&self, creator: &Creator, bytes: &[u8], at: u64) -> Vec<u8> {
        self.scanned(creator, bytes).await;
        self.post_on_node(creator, bytes, at).await
    }

    /// Registers a manifest of the video `bytes` at the node at `at`.
    async fn post_on_node(&self, creator: &Creator, bytes: &[u8], at: u64) -> Vec<u8> {
        let envelope = creator.manifest_with(&[there(bytes, MediaType::Mp4)], at, None);
        let id = ContentId::of(&envelope);
        self.site.post_naming(&envelope, &id).await;
        let registered = self.site.register(creator, &envelope).await;
        registered.assert_status(StatusCode::CREATED);
        envelope
    }

    fn at_node(&self, id: ContentId) -> bool {
        self.site.storage.state().objects.contains_key(&id)
    }

    /// Whether the hub's own storage serves anything that was made of a video or
    /// a sound.
    async fn derived_is_served(&self) -> bool {
        let made = "SELECT content_id FROM media.derived_objects";
        let made: Vec<Vec<u8>> = sqlx::query_scalar(made)
            .fetch_all(&self.pool)
            .await
            .unwrap();
        for id in made {
            if self.served(ContentId::from_bytes(&id).unwrap()).await {
                return true;
            }
        }
        false
    }

    /// How many uploads the node took since the last call.
    fn took(&self) -> Vec<usize> {
        std::mem::take(&mut self.node.took.lock().unwrap())
    }
}

/// The whole way of a post with a photo, a video and a file of sound. Once it
/// is out, everything a player streams is at the node for as long as the post
/// is, and nothing at the hub outlasts the hold of the uploads. The bytes sent
/// count for the author.
#[sqlx::test(migrations = false)]
async fn a_video_and_a_sound_go_to_the_node_through_the_hub(pool: PgPool) {
    let (world, _service, quill) = connected(pool).await;
    let photo = images::png(1);
    let (film, song) = (clean_copy("good.mp4"), clean_copy("sound.m4a"));
    world.site.storage.put(&photo);
    world.upload_for_node(&quill, &film, MediaType::Mp4).await;
    world
        .upload_for_node(&quill, &song, MediaType::AudioMp4)
        .await;
    let items = [
        there(&photo, MediaType::Png),
        there(&film, MediaType::Mp4),
        there(&song, MediaType::AudioMp4),
    ];
    let envelope = quill.manifest_with(&items, START, None);
    let early = world.site.register(&quill, &envelope).await;
    let recordings = [&film, &song].map(|bytes| ContentId::of(bytes));
    early.assert_refused_objects(CONFLICT, "scan_pending", &recordings);
    assert!(world.took().is_empty());
    while world.scan().await {}

    let registered = world.site.register(&quill, &envelope).await;
    registered.assert_status(StatusCode::CREATED);
    let read = world.site.read(&manifest_id(&envelope)).await;
    let node = hex(node_id(1).as_bytes());
    let mut sizes = vec![film.len(), song.len()];
    for (n, source) in [&film, &song].into_iter().enumerate() {
        assert!(world.at_node(ContentId::of(source)));
        let place = &read.body["objects"][n + 1]["locations"];
        assert_eq!(place[0]["provider_id"], node);
        let derived = &read.body["derivations"][n];
        assert_eq!(derived["source"], ContentId::of(source).to_text());
        assert_eq!(derived["locations"][0]["provider_id"], node);
        let signed = unb64(derived["derivation"].as_str().unwrap());
        let manifest = SignedManifest::from_bytes(&envelope).unwrap();
        let now = UnixTime::from_secs(START);
        let manifest = manifest.verify(quill.key.verifying_key(), now).unwrap();
        let derived = SignedDerivation::from_bytes(&signed).unwrap();
        let derived = derived.verify(media_key().verifying_key(), &manifest, now);
        for object in derived.unwrap().contents().objects() {
            let until = world.site.storage.retain_until(object.id());
            assert_eq!(until, Some(START + TERM));
            // Smaller versions still come from the video. The pieces of the
            // sound are for moderators alone.
            assert_eq!(world.served(object.id()).await, n == 0);
            sizes.push(usize::try_from(object.size()).unwrap());
        }
    }
    let mut took = world.took();
    took.sort_unstable();
    sizes.sort_unstable();
    assert_eq!(took, sizes);
    let events = world.site.all_events().await;
    let events = events.iter().map(|(_, event)| event);
    let sent = events.filter(|event| event["source"] == "media_node_uploads");
    let sent = sent.map(|event| {
        assert_eq!(event["entries"][0]["account"], id(quill.account));
        assert_eq!(event["entries"][0]["kind"], "served_bytes");
        let bytes = event["entries"][0]["amount"].as_str().unwrap();
        bytes.parse::<usize>().unwrap()
    });
    assert_eq!(sent.sum::<usize>(), sizes.iter().sum::<usize>());

    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&wren).await;
    world.pass(HOLD_ENDS).await;
    // The preview of the photo, and what plays of the others, for moderators.
    assert_eq!(world.stored_files(), 1 + sizes.len() - 2);
    // Another post with the same video needs no upload. Others do.
    let again = quill.manifest_with(&items[1..2], HOLD_ENDS, None);
    let again = world.site.register(&quill, &again).await;
    again.assert_status(StatusCode::CREATED);
    // Neither does a story that runs once the other side of a collaboration
    // approved its draft, whose manifest is another one that expires.
    let story = quill.manifest_with(&items[..2], HOLD_ENDS, Some(HOLD_ENDS + 86_400));
    let runs = world.site.register(&quill, &story).await;
    runs.assert_status(StatusCode::CREATED);
    assert!(matches!(
        world.recording(&story).await,
        Recording::Playable { .. }
    ));
    assert!(world.took().is_empty());
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
    assert!(!world.derived_is_served().await);
    let theirs = wren.manifest_with(&items[1..2], HOLD_ENDS, None);
    let theirs = world.site.register(&wren, &theirs).await;
    theirs.assert_refused_objects(CONFLICT, "objects_missing", &[ContentId::of(&film)]);

    // Without that copy no video is out on a node.
    world
        .sql("UPDATE media.manifest_objects SET for_moderators = false")
        .await;
    let later = HOLD_ENDS + 1;
    world.pass(later).await;
    assert_eq!(world.stored_files(), 1);
    let last = quill.manifest_with(&items[1..2], later, None);
    let last = world.site.register(&quill, &last).await;
    last.assert_refused_objects(CONFLICT, "scan_pending", &[ContentId::of(&film)]);
}

/// The hub keeps the smallest version of a video that is on a node, for
/// moderators alone: after every hold, while the post is out or a case needs it,
/// and not for the person's account.
#[sqlx::test(migrations = false)]
async fn moderators_can_play_the_smallest_version_of_a_video_on_a_node(pool: PgPool) {
    let (world, service, quill) = connected(pool).await;
    let envelope = world.video_on_node(&quill, &video("posted"), START).await;
    let manifest = ContentId::of(&envelope);
    service.convert(&smaller("posted")).await;
    let all = world.derived(&quill, &envelope).await;
    // 1280x720, 854x480, 640x360 and the posted one, and the list of these.
    let versions: Vec<_> = all
        .split_inclusive(|object| object.role() == ObjectRole::HlsPlaylist)
        .collect();
    let kept = [versions[2], versions[4]].concat();

    world.pass(HOLD_ENDS).await;
    world.site.need_manifest(&manifest, ManifestUse::Kept).await;
    world.site.release(quill.account, &manifest).await;
    world.pass(HOLD_ENDS + 1).await;
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
    for object in &all {
        let id = object.id();
        let read = ws_media::MediaRecords.image_for_case(&world.site.state, manifest, id);
        let read = read.await.unwrap_or_else(|err| panic!("{err}"));
        let read = read.map(|bytes| ContentId::of(&bytes));
        assert_eq!(read, kept.contains(object).then_some(id));
        assert!(!world.served(id).await);
    }

    world.site.name_manifest(&manifest, false).await;
    world.site.release(quill.account, &manifest).await;
    world.pass(HOLD_ENDS + 2).await;
    assert_eq!(world.stored_files(), 0);
}

/// A hub that stops before it ends its own hold on that copy leaves it for a few
/// minutes.
#[sqlx::test(migrations = false)]
async fn what_moderators_can_play_is_served_for_minutes_if_the_hub_stops_halfway(pool: PgPool) {
    let (world, _service, quill) = connected(pool).await;
    let song = clean_copy("sound.m4a");
    world
        .upload_for_node(&quill, &song, MediaType::AudioMp4)
        .await;
    let envelope = quill.manifest_with(&[there(&song, MediaType::AudioMp4)], START, None);
    world.site.register(&quill, &envelope).await;
    while world.scan().await {}
    let stops = "CREATE FUNCTION stops() RETURNS trigger LANGUAGE plpgsql AS
                 $$ BEGIN RAISE EXCEPTION 'the hub stops here'; END $$";
    world.sql(stops).await;
    let stops = "CREATE TRIGGER stops BEFORE DELETE ON storage.account_holds
                 FOR EACH ROW EXECUTE FUNCTION stops()";
    world.sql(stops).await;
    let cut_off = world.site.register(&quill, &envelope).await;
    assert_eq!(cut_off.status, StatusCode::SERVICE_UNAVAILABLE);
    world
        .sql("DROP TRIGGER stops ON storage.account_holds")
        .await;
    // The author's own hold on it goes with the upload.
    let path = format!("/media/scans/20/{}", ContentId::of(&song).to_text());
    let given_up = world.site.call("DELETE", &path, Some(quill.account)).await;
    given_up.assert_status(StatusCode::NO_CONTENT);
    assert!(world.derived_is_served().await);
    world.set_clock(START + 600).await;
    assert!(!world.derived_is_served().await);
}

/// A node that fails publishes nothing, wherever it does, and a later try sends
/// only what the node lacks. A photo does not wait meanwhile.
#[sqlx::test(migrations = false)]
async fn a_node_that_fails_gets_the_rest_of_a_video_later(pool: PgPool) {
    let (world, _service, quill) = connected(pool).await;
    let film = clean_copy("good.mp4");
    let source = world.scanned(&quill, &film).await;
    let envelope = quill.manifest_with(&[there(&film, MediaType::Mp4)], START, None);
    let register = async || world.site.register(&quill, &envelope).await;
    let silent = |silent| world.site.storage.state().unavailable = silent;
    let post_photo = async |n| {
        let photo = images::png(n);
        world.site.storage.put(&photo);
        let photo = quill.manifest_with(&[there(&photo, MediaType::Png)], START, None);
        let photo = world.site.register(&quill, &photo).await;
        photo.assert_status(StatusCode::CREATED);
    };

    world.node.full.store(true, Ordering::SeqCst);
    let full = register().await;
    full.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_full");
    // Nothing went over the line, so nothing counts.
    let events = world.site.all_events().await;
    let mut events = events.iter().map(|(_, event)| &event["source"]);
    assert!(events.all(|source| source != "media_node_uploads"));
    world.node.full.store(false, Ordering::SeqCst);
    // The lease that asks what the node has, and then the video.
    let gone = world.node.during(2, register(), async {
        post_photo(1).await;
        silent(true);
        world.node.may_end.notify_one();
    });
    let gone = gone.await;
    gone.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_unreachable");
    assert!(world.took().is_empty());
    silent(false);

    // Two more leases of the video, one of what a player streams, and the
    // second piece of it.
    let gone = world.node.during(7, register(), async {
        post_photo(2).await;
        silent(true);
        world.node.may_end.notify_one();
    });
    let gone = gone.await;
    gone.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_unreachable");
    assert!(world.at_node(source));
    assert_eq!(world.recording(&envelope).await, Recording::Pending);
    let first = world.took();
    silent(false);
    register().await.assert_status(StatusCode::OK);
    assert!(matches!(
        world.recording(&envelope).await,
        Recording::Playable { .. }
    ));
    let rest = world.took();
    assert_eq!((first.len(), rest.len()), (2, 3));
}

/// Whoever gives up a post, disconnects or deletes the account takes the video
/// from the hub at once, also while it is on its way. What the account posted at
/// the hub stays, and so does its photo that waits for a post.
#[sqlx::test(migrations = false)]
async fn a_video_that_is_given_up_leaves_the_hub_at_once(pool: PgPool) {
    let (world, _service, quill) = connected(pool).await;
    let kept = clean_copy("no_audio.mp4");
    let disconnect = async || {
        let gone = world
            .site
            .call("DELETE", "/media/nodes", Some(quill.account));
        gone.await.assert_status(StatusCode::NO_CONTENT);
    };
    disconnect().await;
    let post = quill.manifest_with(&[original(&kept, MediaType::Mp4)], START, None);
    world.upload(&quill, &kept).await;
    world.site.register(&quill, &post).await;
    world.scan().await;
    let posted = world.site.register(&quill, &post).await;
    posted.assert_status(StatusCode::CREATED);
    let photo = world.upload(&quill, &object(1, 2500)).await;
    let before = world.usage(quill.account).await.stored_bytes;

    let film = clean_copy("good.mp4");
    let path = format!("/media/scans/16/{}", ContentId::of(&film).to_text());
    let mut at = START;
    for how in ["given up", "disconnected", "deleted"] {
        // An account changes its node once an hour.
        at += 3600;
        world.set_clock(at).await;
        let code = connect_code(&hub_root(), 1, quill.account, NODE_URL, at);
        let body = json!({ "code": code }).to_string().into_bytes();
        let caller = Some(quill.account);
        let connected = world.site.call_with("POST", "/media/nodes", caller, body);
        connected.await.assert_status(StatusCode::OK);
        world.site.storage.state().objects.clear();
        if how == "given up" {
            // Before its scan, and after the hub forgot its grant.
            world.upload_for_node(&quill, &film, MediaType::Mp4).await;
            world.video(&quill, "PUT", ContentId::of(&film)).await;
            world.pass(at + 1800).await;
            assert_eq!(world.grant_rows().await, 0);
            let given_up = world.site.call("DELETE", &path, caller).await;
            given_up.assert_status(StatusCode::NO_CONTENT);
            assert_eq!(world.usage(quill.account).await.stored_bytes, before);
        }
        let source = world.scanned(&quill, &film).await;
        assert!(world.usage(quill.account).await.stored_bytes > before);
        let envelope = quill.manifest_with(&[there(&film, MediaType::Mp4)], at, None);
        let end = async {
            match how {
                "given up" => {
                    let given_up = world.site.call("DELETE", &path, caller).await;
                    given_up.assert_status(StatusCode::NO_CONTENT);
                }
                "disconnected" => disconnect().await,
                _ => {
                    world.site.delete_account(quill.account).await;
                    world.site.run_outbox().await;
                }
            }
            world.node.may_end.notify_one();
        };
        let registered = world.site.register(&quill, &envelope);
        let registered = world.node.during(2, registered, end).await;
        assert!(!registered.status.is_success(), "{how}");
        assert!(!world.served(source).await, "{how}");
        let left = world.usage(quill.account).await.stored_bytes;
        let deleted = how == "deleted";
        assert_eq!(left, if deleted { 0 } else { before }, "{how}");
        assert_eq!(world.served(photo).await, !deleted, "{how}");
        assert_eq!(world.served(ContentId::of(&kept)).await, !deleted);
        if how == "given up" {
            disconnect().await;
        }
    }
}

/// The smaller versions follow the video to the node, and leave the hub then,
/// for everybody who posted it.
/// One whose node is silent plays as posted, and so does one that waited until
/// the hub had it no more. What the hub makes late of an upload goes with it.
#[sqlx::test(migrations = false)]
async fn the_smaller_versions_of_a_video_go_to_the_node(pool: PgPool) {
    let (world, service, quill) = connected(pool).await;
    // The upload that was checked is the one of another person.
    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&wren).await;
    world.scanned(&wren, &video("posted")).await;
    let envelope = world.video_on_node(&quill, &video("posted"), START).await;
    let posted = world.derivation(&envelope).await;
    let held = async || world.usage(quill.account).await.stored_bytes;
    let size = |name| u64::try_from(video(name).len()).unwrap();
    service.convert(&smaller("posted")).await;
    assert_eq!(held().await, size("posted"));
    world.post_on_node(&wren, &video("posted"), START).await;
    assert!(!world.derived_is_served().await);
    let all = world.derived(&quill, &envelope).await;
    assert_ne!(world.derivation(&envelope).await, posted);
    for object in &all {
        assert!(world.at_node(object.id()));
        let until = world.site.storage.retain_until(object.id());
        assert_eq!(until, Some(START + TERM));
    }

    world.scanned(&wren, &video("large")).await;
    let envelope = world.video_on_node(&quill, &video("large"), START).await;
    world.set_clock(START + 1).await;
    world.post_on_node(&wren, &video("large"), START).await;
    let posted = world.derivation(&envelope).await;
    world.site.storage.state().unavailable = true;
    service.convert(&smaller("large")).await;
    assert_eq!(world.derivation(&envelope).await, posted);
    assert_eq!(held().await, size("posted") + size("large"));
    assert!(!world.derived_is_served().await);
    assert_eq!(world.jobs().await, vec![("done".to_owned(), 1); 2]);
    world.site.storage.state().unavailable = false;

    world.video_on_node(&quill, &video("middle"), START).await;
    let late = video("small");
    world.upload_for_node(&quill, &late, MediaType::Mp4).await;
    world.video(&quill, "PUT", ContentId::of(&late)).await;
    world.set_clock(START + UPLOAD_HOLD_SECS - 60).await;
    assert!(world.scan().await);
    assert!(held().await > 4 * size("small"));
    world.set_clock(HOLD_ENDS + 1).await;
    assert_eq!(held().await, 0);
    assert!(!convert_next_video(&service.state).await.unwrap());
    assert_eq!(world.jobs().await.len(), 2);
}

/// What a post at the hub needs stays there, also if the hub makes the same of a
/// video for a node. Neither post gets a new version once it is only kept for
/// a case.
#[sqlx::test(migrations = false)]
async fn a_post_at_the_hub_keeps_what_a_video_for_a_node_shares(pool: PgPool) {
    let (mut world, service, quill) = start(pool, 20 * ROOM).await;
    world.site = world.site.with(service.servers.clone());
    let (large, middle) = (video("large"), video("middle"));
    let here = world.post(&quill, &large, START).await;
    let alone = world.derived(&quill, &here).await;
    service.convert(&smaller("large")).await;
    let all = world.derived(&quill, &here).await;
    world.connect_node(&quill).await;

    // The node of another person has no room for the list of all versions, so
    // their post has the one that was posted.
    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&wren).await;
    *world.node.too_much.lock().unwrap() = Some(all.last().unwrap().id());
    let theirs = world.video_on_node(&wren, &large, START).await;
    assert_eq!(world.derived(&wren, &theirs).await, alone);

    let [ours, other] = [&large, &middle].map(|bytes| ContentId::of(bytes));
    let shared = b"a piece of both";
    world.attach(&quill, &here, ours, &[shared]).await;
    let there = world.video_on_node(&quill, &middle, START).await;
    world.derive(&quill, other, shared).await.unwrap();
    service.convert(&smaller("middle")).await;
    world.set_clock(HOLD_ENDS).await;
    assert!(world.served(ContentId::of(shared)).await);

    world
        .sql("UPDATE media.leases SET kept = true, renew = false")
        .await;
    for (envelope, source) in [(here, ours), (there, other)] {
        let manifest = ContentId::of(&envelope);
        let late = attach_derivation(&world.site.state, &manifest, &source, all.clone());
        let refused = Err(DerivationError::Refused(Code::ManifestNotFound));
        assert_eq!(late.await, refused);
    }
}

/// A large file is never in memory whole on its way.
#[sqlx::test(migrations = false)]
async fn a_large_video_goes_to_the_node_in_pieces(pool: PgPool) {
    let (world, _service, quill) = connected(pool).await;
    let small = world.scanned(&quill, &clean_copy("good.mp4")).await;
    // The hub's verdict on the small one stands for one of 5 MB.
    let large = object(1, 5_000_000);
    world.upload_for_node(&quill, &large, MediaType::Mp4).await;
    for sql in [
        "UPDATE media.video_scans SET content_id = $1 WHERE content_id = $2",
        "UPDATE media.derived_objects SET source = $1 WHERE source = $2",
    ] {
        let sql = sqlx::query(sql).bind(ContentId::of(&large).to_bytes().to_vec());
        let done = sql.bind(small.to_bytes().to_vec()).execute(&world.pool);
        done.await.unwrap();
    }
    let envelope = quill.manifest_with(&[there(&large, MediaType::Mp4)], START, None);
    let registered = world.site.register(&quill, &envelope).await;
    registered.assert_status(StatusCode::CREATED);
    assert!(world.at_node(ContentId::of(&large)));
    assert_eq!(world.node.largest.load(Ordering::SeqCst), 1 << 20);
}
