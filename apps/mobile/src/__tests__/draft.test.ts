// The draft store, the one owner of the post being written: its photos and
// their copies, the pending post, and the schedule of the next run after a
// retry. It runs against the account API in memory with a clock the test
// moves, and each test checks what the hub and the provider received.

import { ApiProblem } from "@whitespace/api-client";
import { avifClaiming, png } from "@whitespace/crypto/test-png";
import type { MessageId } from "@whitespace/i18n";
import type { PhotoPrep } from "../photos/prepare";
import type { PhotoKit } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { AUTO_RETRIES, type DraftEvents, DraftStore, MAX_PHOTOS, unfinished } from "../state/draft";
import { pictureLoader } from "../state/lastDraft";
import { flush, manualClock } from "../testing/manualClock";
import { type AbandonStep, memoryApi, OWN, type PublishStep, photo } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";

function setup({ photos = false, avif = false } = {}) {
  const kit = memoryPhotos({ avif });
  const memory = memoryApi({}, photos || avif ? { photos: kit.kit } : {});
  const time = manualClock();
  const said: MessageId[] = [];
  let published = 0;
  let mayHold = 0;
  const events: DraftEvents = {
    published: () => {
      published += 1;
    },
    mayHold: () => {
      mayHold += 1;
    },
    say: (message) => said.push(message),
  };
  const draft = new DraftStore(memory.api, events, memory.api.pendingStore(), time.clock);
  return {
    memory,
    kit,
    time,
    draft,
    said,
    counts: () => ({ published, mayHold }),
  };
}

const picked = (name: string, seed: number, width = 160, height = 120) => ({
  name,
  blob: new Blob([png(width, height, seed)]),
});

describe("publishing", () => {
  it("publishes the text and empties the draft but keeps the language", async () => {
    const { memory, draft, counts } = setup();
    draft.setText("  Hello\r\n\r\n\r\nthere  ");
    expect(await draft.publish("de")).toBe(true);
    expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({
      parts: [{ kind: "text", text: "Hello\n\nthere" }],
    });
    expect(draft.getSnapshot()).toMatchObject({
      text: "",
      language: "de",
      photos: [],
      publishing: { kind: "published" },
      pending: "none",
    });
    expect(counts().published).toBe(1);
    draft.setText("Next");
    expect(draft.getSnapshot().publishing).toEqual({ kind: "open", problem: null });
  });

  it("signs the label with each try of a post, and starts the next post without it", async () => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "refused", code: "invalid_characters", block: 0 });
    draft.setPaidPartnership(true);
    draft.setText("Text");
    expect(await draft.publish(null)).toBe(false);
    draft.setText("Text, fixed");
    expect(await draft.publish(null)).toBe(true);
    draft.setText("Next");
    expect(await draft.publish(null)).toBe(true);
    expect(memory.world.posts.get(OWN)).toMatchObject([
      { paidPartnership: false },
      { paidPartnership: true },
    ]);
  });

  it("sends nothing for an empty draft", async () => {
    const { memory, draft } = setup();
    draft.setText("  \n ");
    expect(await draft.publish(null)).toBe(false);
    expect(memory.calls().runs).toBe(0);
  });

  it("opens the draft with the refusal when the hub refuses it before it holds a post", async () => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "refused", code: "invalid_characters", block: 0 });
    draft.setText("Text");
    expect(await draft.publish(null)).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      text: "Text",
      publishing: {
        kind: "open",
        problem: { at: "text", problem: { kind: "post_text", code: "invalid_characters" } },
      },
      pending: "unsigned",
    });
    // The next try is the next value of the same pending post.
    draft.setText("Text, fixed");
    expect(await draft.publish(null)).toBe(true);
    expect(memory.prepared.map((post) => post.blocks)).toEqual([
      [{ kind: "text", text: "Text" }],
      [{ kind: "text", text: "Text, fixed" }],
    ]);
  });

  it("keeps a post the hub may hold after a refusal, and locks the draft", async () => {
    const { memory, draft, counts } = setup();
    memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
    draft.setText("Kept");
    await draft.publish(null);
    expect(draft.getSnapshot()).toMatchObject({
      publishing: { kind: "kept", problem: { at: "screen", problem: { kind: "unexpected" } } },
      pending: "signed",
    });
    expect(counts().mayHold).toBe(1);
    draft.setText("Changed");
    expect(draft.getSnapshot().text).toBe("Kept");
    // Sending again sends the same signed post.
    expect(await draft.publish(null)).toBe(true);
    expect(memory.publications).toEqual(["post-1", "post-1"]);
  });

  it("empties the draft and says so when the post was published and deleted since", async () => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "stored_then_lost" });
    draft.setText("Gone");
    await draft.publish(null);
    await memory.api.deletePost("post-1");
    expect(await draft.tryNow()).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      text: "",
      publishing: { kind: "open", problem: { at: "screen", problem: { kind: "post_deleted" } } },
      pending: "none",
    });
  });

  it("stops a run while nothing is signed, and keeps the draft for the next try", async () => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "hang" });
    draft.setText("Text");
    const run = draft.publish(null);
    await flush();
    expect(draft.getSnapshot().pending).toBe("unsigned");
    draft.stop();
    expect(await run).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({ publishing: { kind: "open" }, text: "Text" });
    expect(await draft.publish(null)).toBe(true);
  });

  it("starts no run after Stop when the answer scan_pending comes all the same", async () => {
    const { memory, time, draft } = setup();
    const run = memory.api.publishPost;
    memory.api.publishPost = async (options) => {
      draft.stop();
      const ended = await run(options);
      return ended.kind === "aborted"
        ? { ...ended, kind: "retry", reason: "scan_pending", after: null }
        : ended;
    };
    draft.setText("Text");
    expect(await draft.publish(null)).toBe(false);
    expect(draft.getSnapshot().publishing).toEqual({ kind: "open", problem: null });
    expect(time.pending()).toEqual([]);
  });
});

describe("the schedule after a retry", () => {
  it("waits 5, 10, 20, 40 and 60 seconds, then waits for the person", async () => {
    const { memory, draft, time, said } = setup();
    const lost: PublishStep = { kind: "retry", reason: "network", after: null };
    memory.publishSteps(lost, lost, lost, lost, lost, lost);
    draft.setText("Offline");
    await draft.publish(null);
    const waits: number[] = [];
    for (let run = 1; run <= AUTO_RETRIES; run += 1) {
      const publishing = draft.getSnapshot().publishing;
      if (publishing.kind !== "waiting" || publishing.dueAt === null) throw new Error("no wait");
      waits.push(publishing.dueAt - time.clock.now());
      expect(time.pending()).toEqual([waits.at(-1)]);
      await time.advance(waits.at(-1) ?? 0);
    }
    expect(waits).toEqual([5_000, 10_000, 20_000, 40_000, 60_000]);
    expect(memory.calls().runs).toBe(AUTO_RETRIES + 1);
    expect(draft.getSnapshot().publishing).toEqual({
      kind: "waiting",
      reason: "network",
      dueAt: null,
      upload: null,
    });
    expect(time.pending()).toEqual([]);
    // Said once, at the first stop, not at each run.
    expect(said.filter((message) => message === "compose.paused")).toHaveLength(1);
    // The person's try starts a new streak.
    expect(await draft.tryNow()).toBe(true);
  });

  it("counts anew once more bytes are at the provider", async () => {
    const { memory, draft, time } = setup();
    const lost: PublishStep = { kind: "retry", reason: "network", after: null };
    memory.publishSteps(lost, lost, lost, lost);
    const arrived = [[0], [40], [40, 80], [80]];
    const run = memory.api.publishPost;
    memory.api.publishPost = (options) => {
      for (const heldBytes of arrived.shift() ?? []) {
        options.onProgress?.({ stage: "uploading", held: 0, total: 1, heldBytes, totalBytes: 120 });
      }
      // The fake reports no bytes of its own.
      return run({ ...options, onProgress: () => {} });
    };
    draft.setText("A bad line");
    await draft.publish(null);
    const waits: (number | undefined)[] = [];
    for (let run = 1; run <= 4; run += 1) {
      waits.push(time.pending()[0]);
      await time.advance(waits.at(-1) ?? 0);
    }
    expect(waits).toEqual([5_000, 5_000, 5_000, 10_000]);
  });

  it("asks the person again when the project of a waiting post went public, and sends nothing to everyone before", async () => {
    const { memory, draft, time } = setup();
    const project = {
      id: "b1".repeat(16),
      name: "Night Shift",
      readers: "members",
      publicAt: 1_800_000_000,
      publicWithPart: true,
      takesPosts: true,
    } as const;
    memory.publishSteps(
      { kind: "retry", reason: "network", after: null },
      { kind: "refused", code: "project_public" },
    );
    draft.setText("For us");
    draft.setPage("project", project);
    await draft.publish(null);
    await time.advance(5_000);
    expect(draft.getSnapshot()).toMatchObject({
      publishing: {
        kind: "open",
        problem: { at: "screen", problem: { kind: "not_published", why: "now_public" } },
      },
      pages: { project: { readers: "everyone", publicAt: null, publicWithPart: false } },
    });
    const asked = () =>
      memory.requests
        .filter((request) => request.startsWith("PUT"))
        .map((request) => JSON.parse(request.slice(request.indexOf("{"))));
    const there = { organisation: null, project: project.id };
    const forMembers = { ...there, on_timeline: false, members_only: true };
    expect(asked()).toEqual([forMembers]);
    await draft.publish(null);
    expect(asked().at(-1)).toEqual({ ...there, on_timeline: true });
  });

  it("waits as long as the hub asks, and no longer", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "retry", reason: "rate_limited", after: 90 });
    draft.setText("Busy hub");
    await draft.publish(null);
    expect(time.pending()).toEqual([90_000]);
    await time.advance(89_999);
    expect(memory.calls().runs).toBe(1);
    await time.advance(1);
    expect(memory.calls().runs).toBe(2);
    expect(draft.getSnapshot().publishing).toEqual({ kind: "published" });
  });

  it("asks again until the hub has checked a video, as one try that the person can stop", async () => {
    const { memory, draft, time, said } = setup();
    const checks: PublishStep = { kind: "retry", reason: "scan_pending", after: 5 };
    memory.publishSteps(...Array.from({ length: 8 }, () => checks));
    draft.setText("A video");
    const stopped = draft.publish(null);
    await flush();
    expect(draft.getSnapshot().publishing).toMatchObject({ kind: "sending", checking: true });
    draft.stop();
    expect(await stopped).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({ text: "A video", publishing: { kind: "open" } });

    const sent = draft.publish(null);
    await flush();
    // Longer than the tries after a failure.
    for (let ask = 0; ask < 7; ask += 1) await time.advance(5_000);
    expect(await sent).toBe(true);
    expect(said.filter((message) => message === "compose.wait.scan")).toHaveLength(2);
  });

  it("schedules no wait longer than 15 minutes", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "retry", reason: "rate_limited", after: 15 * 60 + 1 });
    draft.setText("Much later");
    await draft.publish(null);
    expect(time.pending()).toEqual([]);
    expect(draft.getSnapshot().publishing).toMatchObject({ kind: "waiting", dueAt: null });
  });

  it("stops the wait when the person stops, while nothing is signed", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "retry", reason: "unavailable", after: null });
    draft.setText("Stop me");
    await draft.publish(null);
    draft.stop();
    expect(time.pending()).toEqual([]);
    expect(draft.getSnapshot().publishing).toEqual({ kind: "open", problem: null });
    await time.advance(60_000);
    expect(memory.calls().runs).toBe(1);
  });

  it("keeps a signed post's wait: only an edit gives it up", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "stored_then_lost" });
    draft.setText("Signed");
    await draft.publish(null);
    draft.stop();
    expect(time.pending()).toEqual([5_000]);
    expect(draft.getSnapshot().pending).toBe("signed");
  });
});

describe("an edit of a kept post", () => {
  const kept = async (step?: AbandonStep) => {
    const context = setup();
    context.memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
    if (step !== undefined) context.memory.abandonSteps(step);
    context.draft.setText("Kept");
    await context.draft.publish(null);
    await context.draft.edit();
    return context;
  };

  it("opens the draft as it was when the hub holds nothing", async () => {
    const { draft, said } = await kept();
    expect(draft.getSnapshot()).toMatchObject({
      text: "Kept",
      publishing: { kind: "open", problem: null },
      pending: "none",
    });
    expect(said).toContain("compose.absent");
  });

  it("takes the post as published when the hub has it", async () => {
    const context = setup();
    context.memory.publishSteps({ kind: "stored_then_lost" });
    context.draft.setText("Stored");
    await context.draft.publish(null);
    await context.draft.edit();
    expect(context.draft.getSnapshot()).toMatchObject({
      text: "",
      publishing: { kind: "published" },
    });
    expect(context.time.pending()).toEqual([]);
  });

  it.each([
    [
      { kind: "in_flight", after: 120 },
      { kind: "post_settling", retryAt: 1_800_000_120 },
    ],
    [{ kind: "retry" }, { kind: "unreachable" }],
    [{ kind: "device_not_accepted" }, { kind: "device_not_accepted" }],
  ] as const)("keeps the post given up and says why: %j", async (step, problem) => {
    const { draft } = await kept(step);
    expect(draft.getSnapshot()).toMatchObject({
      text: "Kept",
      publishing: { kind: "kept", problem: { at: "screen", problem } },
      pending: "abandoning_signed",
    });
    // Sending again is over: the value is given up.
    expect(await draft.publish(null)).toBe(false);
  });
});

describe("before a sign-out", () => {
  const none = { type: "about:blank", title: null, detail: null, instance: null, pointer: null };
  const closed = { ...none, code: "account_closed", block: null, objects: null, until: null };
  const CLOSED = new ApiProblem(403, closed, {}, new Headers());
  const unfinished = async () => {
    const context = setup();
    context.memory.publishSteps({ kind: "stored_then_lost" });
    context.draft.setText("Unfinished");
    await context.draft.publish(null);
    return context;
  };

  it("lets a sign-out go on when nothing is pending, and asks the hub nothing", async () => {
    const { memory, draft } = setup();
    draft.setText("Only a draft");
    expect(await draft.beforeSignOut()).toEqual({ ok: true });
    expect(memory.calls().abandons).toBe(0);
  });

  it("gives the pending post up, stops the timer, and lets the sign-out go on", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "retry", reason: "network", after: null });
    draft.setText("Not signed yet");
    await draft.publish(null);
    expect(await draft.beforeSignOut()).toEqual({ ok: true });
    expect(memory.calls().abandons).toBe(1);
    expect(time.pending()).toEqual([]);
    expect(draft.getSnapshot().pending).toBe("none");
  });

  it("stops a run first, then gives the post up", async () => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "hang" });
    draft.setText("In flight");
    void draft.publish(null);
    await flush();
    expect(await draft.beforeSignOut()).toEqual({ ok: true });
    expect(memory.calls()).toEqual({ runs: 1, abandons: 1 });
    expect(memory.publications).toEqual([]);
  });

  it("lets a sign-out anyway go on without giving the post up, and stops the run", async () => {
    const { memory, draft, time } = setup();
    memory.publishSteps({ kind: "retry", reason: "network", after: null });
    draft.setText("Left as it is");
    await draft.publish(null);
    expect(await draft.beforeSignOut(false)).toEqual({ ok: true });
    expect(memory.calls()).toEqual({ runs: 1, abandons: 0 });
    expect(time.pending()).toEqual([]);
  });

  it("lets the sign-out go on when the hub has the post", async () => {
    const { draft } = await unfinished();
    expect(await draft.beforeSignOut()).toEqual({ ok: true });
    expect(draft.getSnapshot()).toMatchObject({ text: "", publishing: { kind: "published" } });
  });

  it.each<[string, AbandonStep]>([
    ["no longer accepts the device", { kind: "device_not_accepted" }],
    ["closed the account", { kind: "retry", error: CLOSED }],
  ])("lets the sign-out go on when the hub %s", async (_, step) => {
    const { memory, draft } = setup();
    memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
    memory.abandonSteps(step);
    draft.setText("Too late");
    await draft.publish(null);
    expect(await draft.beforeSignOut()).toEqual({ ok: true });
  });

  it.each([
    [
      { kind: "in_flight", after: 300 },
      { kind: "post_settling", retryAt: 1_800_000_300 },
    ],
    [{ kind: "retry" }, { kind: "unreachable" }],
  ] as const)(
    "stops the sign-out and keeps the post when the abandon answers %j",
    async (step, problem) => {
      const { memory, draft } = setup();
      memory.publishSteps({ kind: "refused", code: "unexpected", signed: true });
      memory.abandonSteps(step);
      draft.setText("Stays");
      await draft.publish(null);
      expect(await draft.beforeSignOut()).toEqual({ ok: false, problem });
      expect(draft.getSnapshot()).toMatchObject({
        text: "Stays",
        publishing: { kind: "kept", problem: { at: "screen", problem } },
      });
      // The composer acts again: asking once more gives the post up.
      expect(await draft.beforeSignOut()).toEqual({ ok: true });
    },
  );
});

describe("unfinished work", () => {
  const ask = (draft: DraftStore) => unfinished(draft.getSnapshot());

  it("is text, and none for an empty draft, white space and a published post", async () => {
    const { draft } = setup();
    expect(ask(draft)).toBe(false);
    draft.setText(" \n");
    expect(ask(draft)).toBe(false);
    draft.setText("Slow to write again");
    expect(ask(draft)).toBe(true);
    await draft.publish(null);
    expect(draft.getSnapshot().publishing.kind).toBe("published");
    expect(ask(draft)).toBe(false);
  });

  it("is a photo the person picked", async () => {
    const { draft } = setup({ photos: true });
    await draft.addPhotos([picked("a.png", 1)]);
    expect(ask(draft)).toBe(true);
    draft.removePhoto("photo-1");
    expect(ask(draft)).toBe(false);
  });

  it("is a pending post in a draft emptied after Stop", async () => {
    const stopped = setup();
    stopped.memory.publishSteps({ kind: "hang" });
    stopped.draft.setText("Stopped");
    void stopped.draft.publish(null);
    await flush();
    stopped.draft.stop();
    await flush();
    expect(stopped.draft.getSnapshot()).toMatchObject({
      publishing: { kind: "open" },
      pending: "unsigned",
    });
    stopped.draft.setText("");
    expect(ask(stopped.draft)).toBe(true);
  });
});

describe("photos", () => {
  it("makes a copy of each picked photo and uploads nothing before the person publishes", async () => {
    const { memory, kit, draft } = setup({ photos: true });
    await draft.addPhotos([picked("hill.png", 1, 160, 120), picked("lake.png", 2, 120, 160)]);
    expect(draft.getSnapshot().photos).toMatchObject([
      { name: "hill.png", copy: { kind: "ready", aspect: 5, width: 160, height: 120 } },
      { name: "lake.png", copy: { kind: "ready", aspect: 3, width: 120, height: 160 } },
    ]);
    expect(memory.uploaded).toEqual([]);
    expect(memory.requests).toEqual([]);
    expect(kit.written).toHaveLength(2);
  });

  it("uploads only the copies, never a picked file's bytes", async () => {
    const { memory, kit, draft } = setup({ photos: true });
    const files = [picked("hill.png", 1), picked("lake.png", 2)];
    await draft.addPhotos(files);
    draft.setAltText("photo-1", "A green hill.");
    expect(await draft.publish(null)).toBe(true);
    const sent = await Promise.all(
      memory.uploaded.map(async ({ bytes }) =>
        bytes instanceof Blob ? new Uint8Array(await bytes.arrayBuffer()) : bytes,
      ),
    );
    const copies = await Promise.all(
      kit.written.map(async (blob) => new Uint8Array(await blob.arrayBuffer())),
    );
    const originals = await Promise.all(
      files.map(async ({ blob }) => new Uint8Array(await blob.arrayBuffer())),
    );
    expect(sent).toEqual(copies);
    for (const original of originals) expect(sent).not.toContainEqual(original);
    expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({
      parts: [
        { kind: "image", image: { altText: "A green hill." } },
        { kind: "image", image: { altText: "" } },
      ],
    });
  });

  it("puts the photos first, in the order the person set, then the text", async () => {
    const { memory, draft } = setup({ photos: true });
    await draft.addPhotos([picked("a.png", 1), picked("b.png", 2), picked("c.png", 3)]);
    draft.movePhoto("photo-3", -1);
    draft.movePhoto("photo-1", 1);
    draft.movePhoto("photo-1", 1);
    // A move past either end changes nothing.
    draft.movePhoto("photo-3", -1);
    draft.movePhoto("photo-1", 1);
    const photos = draft.getSnapshot().photos;
    expect(photos.map((photo) => photo.name)).toEqual(["c.png", "b.png", "a.png"]);
    const ids = photos.map((photo) => (photo.copy.kind === "ready" ? photo.copy.contentId : ""));
    draft.setText("Three views.");
    await draft.publish(null);
    expect(memory.prepared[0]?.blocks).toEqual([
      ...ids.map((contentId) => ({ kind: "image", image: expect.objectContaining({ contentId }) })),
      { kind: "text", text: "Three views." },
    ]);
  });

  it("frees the address of a removed photo's copy, and of a copy in another frame", async () => {
    const { kit, draft } = setup({ photos: true });
    await draft.addPhotos([picked("a.png", 1), picked("b.png", 2)]);
    expect(kit.made).toEqual(["memory-copy:1", "memory-copy:2"]);
    await draft.setAspect("photo-1", 1);
    expect(kit.revoked).toEqual(["memory-copy:1"]);
    expect(draft.getSnapshot().photos[0]?.copy).toMatchObject({ aspect: 1, uri: "memory-copy:3" });
    draft.removePhoto("photo-2");
    expect(kit.revoked).toEqual(["memory-copy:1", "memory-copy:2"]);
    expect(draft.getSnapshot().photos.map((photo) => photo.key)).toEqual(["photo-1"]);
  });

  it("frees every address once the post is published, and when the store ends", async () => {
    const published = setup({ photos: true });
    await published.draft.addPhotos([picked("a.png", 1)]);
    await published.draft.publish(null);
    expect(published.kit.revoked).toEqual(["memory-copy:1"]);

    const ended = setup({ photos: true });
    await ended.draft.addPhotos([picked("a.png", 1), picked("b.png", 2)]);
    ended.draft.end();
    expect(ended.kit.revoked).toEqual(["memory-copy:1", "memory-copy:2"]);
  });

  it("lets go of each picked file once no copy can be made from it any more", async () => {
    const { draft } = setup({ photos: true });
    const gone: string[] = [];
    const held = (name: string, shade: number) => {
      const file = picked(name, shade, 64, 64);
      return { ...file, blob: Object.assign(file.blob, { release: () => gone.push(name) }) };
    };
    const files = Array.from({ length: MAX_PHOTOS }, (_, i) => held(`${i}`, i + 2));
    await draft.addPhotos([held("first", 1), held("again", 1), ...files]);
    // Past the limit, then the same photo twice.
    expect(gone).toEqual([`${MAX_PHOTOS - 2}`, `${MAX_PHOTOS - 1}`, "again"]);
    draft.removePhoto("photo-1");
    expect(gone.slice(3)).toEqual(["first"]);
    await draft.publish(null);
    expect(gone).toHaveLength(MAX_PHOTOS + 2);
    draft.end();
    await draft.addPhotos([held("after the end", 1)]);
    expect(gone.at(-1)).toBe("after the end");
  });

  it("frees a copy that arrives after its photo left the draft", async () => {
    let finish: (prep: PhotoPrep) => void = () => {};
    const released: string[] = [];
    const kit: PhotoKit = {
      pick: async () => [],
      prepare: () =>
        new Promise<PhotoPrep>((resolve) => {
          finish = resolve;
        }),
    };
    const memory = memoryApi({}, { photos: kit });
    const draft = new DraftStore(
      memory.api,
      { published: () => {}, mayHold: () => {}, say: () => {} },
      memory.api.pendingStore(),
      manualClock().clock,
    );
    const adding = draft.addPhotos([picked("a.png", 1)]);
    await flush();
    draft.removePhoto("photo-1");
    finish({
      ok: true,
      photo: {
        contentId: "c".repeat(64),
        size: 4,
        mediaType: "image/jpeg",
        width: 4,
        height: 3,
        aspect: 5,
        blob: new Blob(["copy"]),
        uri: "memory-copy:late",
        release: () => released.push("memory-copy:late"),
      },
    });
    await adding;
    expect(released).toEqual(["memory-copy:late"]);
    expect(draft.getSnapshot().photos).toEqual([]);
  });

  it("names each refused file and why, and the same photo twice", async () => {
    const { draft } = setup({ photos: true });
    await draft.addPhotos([
      picked("a.png", 1),
      { name: "notes.txt", blob: new Blob(["A list"]) },
      { name: "loop.gif", blob: new Blob(["GIF89a......"]) },
      picked("again.png", 1),
    ]);
    expect(draft.getSnapshot().photos.map((photo) => photo.name)).toEqual(["a.png"]);
    expect(draft.getSnapshot().refused).toEqual([
      { key: "photo-2", name: "notes.txt", refusal: { kind: "not_image" } },
      { key: "photo-3", name: "loop.gif", refusal: { kind: "format", format: "GIF" } },
      { key: "photo-4", name: "again.png", refusal: { kind: "duplicate" } },
    ]);
  });

  it("leaves out picked files past the limit, so one block stays for the text", async () => {
    const { draft } = setup({ photos: true });
    const files = Array.from({ length: MAX_PHOTOS + 2 }, (_, i) =>
      picked(`${i}.png`, i + 1, 64, 64),
    );
    await draft.addPhotos(files);
    expect(draft.getSnapshot().photos).toHaveLength(MAX_PHOTOS);
    expect(draft.getSnapshot().leftOut).toBe(2);
    expect(MAX_PHOTOS).toBe(31);
  });

  it("keeps the uploads the provider holds when a photo is removed after a stop", async () => {
    const { memory, draft } = setup({ photos: true });
    memory.publishSteps({ kind: "retry", reason: "network", after: null });
    await draft.addPhotos([picked("a.png", 1), picked("b.png", 2)]);
    await draft.publish(null);
    expect(memory.uploaded).toHaveLength(2);
    draft.stop();
    draft.removePhoto("photo-2");
    expect(await draft.publish(null)).toBe(true);
    // The second try revised the same pending post: nothing went up again.
    expect(memory.uploaded).toHaveLength(2);
    expect(
      memory.world.posts.get(OWN)?.[0]?.kind === "text" && memory.world.posts.get(OWN)?.[0],
    ).toMatchObject({
      parts: [{ kind: "image" }],
    });
  });

  it("does not publish while any copy is being made, so no photo on screen is left out", async () => {
    // The first copy is ready at once, the second when the test says.
    const kit = memoryPhotos();
    let finish = () => {};
    const held = new Promise<void>((resolve) => {
      finish = resolve;
    });
    let calls = 0;
    const slow: PhotoKit = {
      pick: kit.kit.pick,
      prepare: async (source, aspect) => {
        calls += 1;
        if (calls === 2) await held;
        return kit.kit.prepare(source, aspect);
      },
    };
    const memory = memoryApi({}, { photos: slow });
    const draft = new DraftStore(
      memory.api,
      { published: () => {}, mayHold: () => {}, say: () => {} },
      memory.api.pendingStore(),
      manualClock().clock,
    );
    draft.setText("Two photos.");
    const adding = draft.addPhotos([picked("a.png", 1), picked("b.png", 2)]);
    await flush();
    expect(draft.getSnapshot().photos.map((photo) => photo.copy.kind)).toEqual(["ready", "making"]);
    expect(await draft.publish(null)).toBe(false);
    expect(memory.calls().runs).toBe(0);
    finish();
    await adding;
    expect(await draft.publish(null)).toBe(true);
    expect(memory.uploaded).toHaveLength(2);
  });

  it("places a refusal of a photo at the photo, and of its alt text at its field", async () => {
    const { memory, draft } = setup({ photos: true });
    await draft.addPhotos([picked("a.png", 1), picked("b.png", 2)]);
    const second = draft.getSnapshot().photos[1]?.copy;
    if (second?.kind !== "ready") throw new Error("no copy");
    memory.publishSteps(
      {
        kind: "refused",
        code: "image_location_metadata",
        objects: [second.contentId],
        at: "upload",
      },
      { kind: "refused", code: "invalid_characters", block: 0 },
    );
    await draft.publish(null);
    expect(draft.getSnapshot().publishing).toEqual({
      kind: "open",
      problem: { at: "photo", photo: "photo-2", fault: "metadata" },
    });
    await draft.publish(null);
    expect(draft.getSnapshot().publishing).toEqual({
      kind: "open",
      problem: { at: "alt", photo: "photo-1", code: "invalid_characters" },
    });
  });
});

describe("a photo on a platform that writes AVIF", () => {
  const types = ({ memory }: ReturnType<typeof setup>) =>
    memory.prepared.map(({ blocks }) =>
      blocks.flatMap((block) => (block.kind === "image" ? [block.image.mediaType] : [])),
    );
  /** Adds the photos and waits for their AVIFs. */
  const add = async (
    { draft }: ReturnType<typeof setup>,
    ...files: ReturnType<typeof picked>[]
  ) => {
    await draft.addPhotos(files);
    const isMade = () =>
      draft.getSnapshot().photos.every(({ copy }) => copy.kind === "ready" && copy.avif);
    for (let i = 0; i < 100 && !isMade(); i += 1) await new Promise(setImmediate);
  };
  const avifOf = ({ draft }: ReturnType<typeof setup>, at = 0) => {
    const copy = draft.getSnapshot().photos[at]?.copy;
    return copy?.kind === "ready" ? copy.avif : undefined;
  };

  it.each<[string, string, (file: Blob) => Promise<Blob | null> | Blob | null]>([
    ["as the AVIF that is done and smaller", "image/avif", (file) => file],
    ["as the JPEG while the AVIF is made", "image/jpeg", () => new Promise(() => {})],
    ["as the JPEG that is smaller", "image/jpeg", (file) => new Blob([file, png(160, 120, 1)])],
    ["as the JPEG when the AVIF failed", "image/jpeg", () => null],
  ])("goes out %s, and the screen shows the JPEG", async (_, type, step) => {
    const world = setup({ avif: true });
    const { memory, kit, draft } = world;
    kit.avifSteps.push(step);
    await draft.addPhotos([picked("hill.png", 1)]);
    await flush();
    expect(draft.getSnapshot().photos[0]?.copy).toMatchObject({ uri: "memory-copy:1" });
    expect(await draft.publish(null)).toBe(true);
    expect(types(world)).toEqual([[type]]);
    const sent = memory.uploaded.map(({ bytes }) => bytes instanceof Blob && bytes.type);
    expect(sent).toEqual([type === "image/avif" ? "" : type]);
    expect(kit.begun[0]?.aborted).toBe(true);
  });

  it.each([
    "media_type_not_supported",
    "image_malformed",
    "image_personal_metadata",
    "scan_failed",
  ] as const)(
    "goes out as one post with the JPEGs once the hub answers %s, and so does the next post",
    async (code) => {
      const world = setup({ avif: true });
      const { memory, kit, draft } = world;
      await add(world, picked("hill.png", 1), picked("lake.png", 2));
      const objects = [avifOf(world, 1) ?? ""];
      memory.publishSteps({ kind: "refused", code, objects, at: "registration" });
      expect(await draft.publish("en")).toBe(true);
      expect(types(world)).toEqual([
        ["image/avif", "image/avif"],
        ["image/jpeg", "image/jpeg"],
      ]);
      expect(memory.publications).toEqual(["post-1"]);
      expect(memory.world.posts.get(OWN)).toHaveLength(1);
      await draft.addPhotos([picked("tree.png", 3)]);
      await flush();
      expect(kit.begun).toHaveLength(2);
      await draft.publish("en");
      expect(types(world).at(-1)).toEqual(["image/jpeg"]);
    },
  );

  it("keeps its AVIFs when the hub refuses a JPEG beside them", async () => {
    const world = setup({ avif: true });
    const { memory, kit, draft } = world;
    kit.avifSteps.push(
      (file) => file,
      () => null,
    );
    await add(world, picked("hill.png", 1));
    await draft.addPhotos([picked("lake.png", 2)]);
    await flush();
    const lake = draft.getSnapshot().photos[1]?.copy;
    const objects = lake?.kind === "ready" ? [lake.contentId] : [];
    memory.publishSteps({ kind: "refused", code: "image_malformed", objects, at: "registration" });
    expect(await draft.publish("en")).toBe(false);
    expect(draft.getSnapshot().publishing).toMatchObject({
      kind: "open",
      problem: { at: "photo", photo: "photo-2", fault: "unreadable" },
    });
    draft.removePhoto("photo-2");
    expect(await draft.publish("en")).toBe(true);
    expect(types(world)).toEqual([["image/avif", "image/jpeg"], ["image/avif"]]);
  });

  it("sends nothing by itself when the person stopped as the hub refused the AVIF", async () => {
    const world = setup({ avif: true });
    const { memory, draft } = world;
    await add(world, picked("hill.png", 1));
    const objects = [avifOf(world) ?? ""];
    memory.publishSteps({ kind: "refused", code: "scan_failed", objects, at: "registration" });
    const run = memory.api.publishPost;
    memory.api.publishPost = async (options) => {
      const answer = await run(options);
      draft.stop();
      memory.api.publishPost = run;
      return answer;
    };
    expect(await draft.publish("en")).toBe(false);
    expect(draft.getSnapshot().publishing).toEqual({ kind: "open", problem: null });
    expect(memory.calls().runs).toBe(1);
    expect(await draft.publish("en")).toBe(true);
    expect(types(world)).toEqual([["image/avif"], ["image/jpeg"]]);
  });

  it("keeps a signed post with its AVIF: the hub may hold it", async () => {
    const world = setup({ avif: true });
    const { memory, draft } = world;
    await add(world, picked("hill.png", 1));
    memory.publishSteps({ kind: "refused", code: "media_type_not_supported", signed: true });
    await draft.publish("en");
    expect(draft.getSnapshot()).toMatchObject({ publishing: { kind: "kept" }, pending: "signed" });
    expect(await draft.publish("en")).toBe(true);
    expect(types(world)).toEqual([["image/avif"]]);
  });

  it("comes back from the last draft as it was sent, and as a JPEG in another frame", async () => {
    const world = setup({ avif: true });
    const { memory, draft } = world;
    const bytes = avifClaiming(160, 120, 1);
    const drawn = { uri: "memory:hill", width: 160, height: 120, bytes: bytes.length };
    const load = pictureLoader(
      { load: async () => ({ bytes, width: 160, height: 120 }) },
      async () => ({ ...drawn, release: () => {} }),
    );
    const image = { ...photo("a".repeat(66), 4 / 3, "A hill."), mediaType: "image/avif" };
    const { original: contentId } = image;
    const blocks = [{ imageOriginal: contentId, aspectRatio: 5 }];
    const last = {
      ...{ id: "draft-1", language: "en", paidPartnership: false },
      parts: [{ kind: "image" as const, image }],
      held: { provider: "b".repeat(64), signer: "", blocks },
    };
    await draft.begin(last, load);
    // It has no JPEG beside it, so a scan that failed is worth another try.
    const objects = [contentId];
    memory.publishSteps({ kind: "refused", code: "scan_failed", objects, at: "registration" });
    expect(await draft.publish("en")).toBe(false);
    expect(draft.getSnapshot().publishing).toMatchObject({
      kind: "waiting",
      reason: "unavailable",
    });
    expect(await draft.publish("en")).toBe(true);
    const sent = { contentId, mediaType: "image/avif", size: bytes.length, altText: "A hill." };
    expect(memory.prepared[0]?.blocks).toMatchObject([{ kind: "image", image: sent }]);
    // The provider holds it already.
    expect(memory.uploaded).toEqual([]);

    const again = setup({ avif: true });
    await again.draft.begin(last, load);
    await again.draft.setAspect("photo-1", 1);
    expect(again.draft.getSnapshot().photos).toMatchObject([
      { copy: { kind: "ready", mediaType: "image/jpeg", aspect: 1 } },
    ]);
  });

  it.each<[string, (draft: DraftStore) => unknown]>([
    ["its photo leaves", (draft) => draft.removePhoto("photo-1")],
    ["its photo gets another frame", (draft) => draft.setAspect("photo-1", 1)],
    ["the session ends", (draft) => draft.end()],
  ])("stops the encoding when %s, and begins with no photo before it ended", async (_, leave) => {
    const { kit, draft } = setup({ avif: true });
    kit.avifSteps.push(() => new Promise(() => {}));
    await draft.addPhotos([picked("hill.png", 1), picked("lake.png", 2)]);
    await flush();
    expect(kit.begun.map(({ aborted }) => aborted)).toEqual([false]);
    leave(draft);
    expect(kit.begun.map(({ aborted }) => aborted)).toEqual([true]);
  });
});

describe("the account's stores", () => {
  afterEach(() => {
    jest.useRealTimers();
  });

  it("end the draft store with them: no timer is left and no run starts afterwards", async () => {
    jest.useFakeTimers();
    const memory = memoryApi();
    memory.publishSteps({ kind: "retry", reason: "network", after: null });
    const { draft } = storesFor(memory.api);
    draft.setText("Waits for its next run.");
    await draft.publish(null);
    expect(draft.getSnapshot().publishing).toMatchObject({ kind: "waiting" });
    expect(jest.getTimerCount()).toBe(1);
    endStores(memory.api);
    expect(jest.getTimerCount()).toBe(0);
    await jest.advanceTimersByTimeAsync(20 * 60_000);
    expect(memory.calls().runs).toBe(1);
  });
});
