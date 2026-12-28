// The browser suite's fixtures of apps/mobile/e2e, with a stack of the
// admin app's own: a test hub whose first owner is a staff key this
// process made, the operations service on the hub's database
// (bins/ws-ops/examples/test_ops.rs), the admin app's export for both,
// and a server that serves it on its own origin. The page reaches the hub
// and the service on their own origins, as a deployment does, and the
// gate lets through only the three. A file that sets
// `test.use({ people: true })` gets the people's app of apps/mobile for the
// same hub as well: it is then what a path opens, and the gate lets it through.
//
// The hub takes payments, through the provider double and its pages
// (bins/ws-api/examples/test_hub/payments.rs).

import { execFile, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";
import type { ApiClient } from "@whitespace/api-client";
import {
  createAccount,
  fromHex,
  loadCrypto,
  MemoryMessageStore,
  MemorySecretStore,
  Messages,
  publishImageStory,
  StaffClient,
  sendComment,
  systemClock,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import {
  acceptedTerms,
  type Film,
  filmStory,
  imageAuthor,
  type Picture,
  ratioCode,
} from "@whitespace/crypto/test-author";
import { startHub, withHandlers } from "@whitespace/crypto/test-hub";
import { test as base, guardFor } from "../../mobile/e2e/fixtures";
import { buildExport as buildPeopleExport } from "../../mobile/e2e/harness/export";
import { openGate } from "../../mobile/e2e/harness/gate";
import { lock } from "../../mobile/e2e/harness/lock";
import { buildsDir } from "../../mobile/e2e/harness/paths";
import { serveApp } from "../../mobile/e2e/harness/server";
import type { Stack } from "../../mobile/e2e/harness/stack";
import { createOrganisation } from "../../mobile/e2e/support/hub";
import { writePolicy } from "../scripts/policy";
import type { ContentRef, ProfileWords } from "../src/moderation/words";

const appDir = join(__dirname, "..");

/** What the owner of a reported profile saves. */
type SavedWords = Omit<ProfileWords, "links" | "title" | "legal_notice">;

export interface Admin {
  /** The first owner, signing in the test's process as an owner's own device would. */
  readonly owner: StaffClient;
  /** The first owner's staff id. */
  readonly ownerId: string;
  /** The operations service's origin, `http://127.0.0.1:PORT`. */
  readonly opsUrl: string;
  /** The admin app's origin and the hub's, for the harness of apps/mobile/e2e. */
  readonly stack: Stack;
  /** The origin of the people's app, once `exportPeople` built it. */
  readonly peopleUrl: string;
  exportPeople(): Promise<void>;
  /**
   * A new account publishes a post of `text` and `pictures`, which it keeps out
   * of the collections in Explore with `keptOut`. Answers the account and the post's id.
   */
  publish(
    text: string,
    pictures?: readonly Picture[],
    keptOut?: boolean,
  ): Promise<{ readonly author: string; readonly postId: string }>;
  /**
   * A new account publishes a post of `text`, `pictures` and `film`, and another
   * reports it with the ground illegal, through the hub's routes. Answers
   * the case it opened, and how its author and its reporter complain once
   * it is decided, which answers the complaint's id. `again` does the same
   * for another post of the same author.
   */
  report(
    text: string,
    notice: Notice,
    pictures?: readonly Picture[],
    film?: Film,
  ): Promise<{
    readonly caseId: string;
    readonly author: string;
    readonly postId: string;
    complain(explanation: string): Promise<string>;
    reporterComplains(explanation: string): Promise<string>;
    again(text: string): ReturnType<Admin["report"]>;
  }>;
  /**
   * A new account publishes a post of `text`, a second one writes a comment
   * of `comment` under it, which the stand-in reviewer publishes, and a
   * third reports the comment against the guideline. Answers the case it
   * opened, the post's id and its author, the comment's writer, and how
   * the writer complains once the case is decided, which answers the
   * complaint's id.
   */
  reportComment(
    text: string,
    comment: string,
  ): Promise<{
    readonly caseId: string;
    readonly postId: string;
    readonly author: string;
    readonly writer: string;
    complain(explanation: string): Promise<string>;
  }>;
  /**
   * A new account publishes a story of a picture, marked as advertising, or of
   * a film, and another reports it against the guideline. Answers the case it opened, the author, and how
   * the author complains once the case is decided, which answers the
   * complaint's id.
   */
  reportStory(shown: Picture | Film): Promise<{
    readonly caseId: string;
    readonly author: string;
    /** The account that reported it, which a story of a picture mentions. */
    readonly reporter: string;
    complain(explanation: string): Promise<string>;
  }>;
  /**
   * A new account saves a profile of `words`, and another reports it
   * against the guideline. Answers the case it opened, the account, and how
   * the owner saves other words, and complains once the case is decided,
   * which answers the complaint's id.
   */
  reportProfile(words: SavedWords): Promise<{
    readonly caseId: string;
    readonly account: string;
    save(words: SavedWords): Promise<void>;
    complain(explanation: string): Promise<string>;
  }>;
  /**
   * A new account creates an organisation of `words` with a public page, and
   * another reports it against the guideline. Answers the case it opened,
   * how the owner names another website, how the owner complains once the
   * case is decided, which answers the complaint's id, and whether the
   * reporter, who is no member, still reads the page.
   */
  reportOrganisation(words: Parameters<typeof createOrganisation>[1]): Promise<{
    readonly caseId: string;
    moveTo(website: string): Promise<void>;
    complain(explanation: string): Promise<string>;
    isPublic(): Promise<boolean>;
  }>;
  /**
   * A new account writes "Look outside." to another, which asks who it is,
   * then answers its own message with "I am at your door." and the question
   * with "You know me.". The other reports the three against the
   * guideline. Answers the case it opened, the account, the conversation's
   * id and the one who reported, whom no page may name, and what the account
   * reads of the messages it was warned for.
   */
  reportMessages(): Promise<{
    readonly caseId: string;
    readonly account: string;
    readonly hidden: readonly string[];
    warnedFor(): Promise<readonly (readonly string[])[]>;
  }>;
}

/** What an illegal report says, besides its category. */
export interface Notice {
  readonly explanation: string;
  readonly name: string;
  readonly email: string;
}

/** What lies over the picture of a reported story. */
export const STORY_WORDS = "Look who fell over.";

/** Publishes a story of `picture` with `STORY_WORDS` that mentions `mention`, marked as advertising, and answers its id. */
async function imageStory(
  crypto: WhitespaceCrypto,
  { session, client }: Awaited<ReturnType<typeof account>>,
  { bytes, ...shape }: Picture,
  mention: string,
): Promise<string> {
  const published = await publishImageStory({
    crypto,
    session,
    client,
    clock: systemClock,
    image: {
      ...shape,
      contentId: crypto.contentId(bytes),
      size: bytes.length,
      mediaType: "image/png",
      aspectRatio: ratioCode(shape.width, shape.height),
    },
    bytes: async () => bytes,
    paidPartnership: true,
    words: { place: "bottom", text: STORY_WORDS },
    mention,
  });
  if (published.kind !== "published") throw new Error(`publish: ${published.kind}`);
  return published.storyId;
}

/** An account of its own at the hub, signing in this process. */
async function account(crypto: WhitespaceCrypto, hub: { url: string; rootKey: Uint8Array }) {
  const made = await createAccount(crypto, {
    ...(await acceptedTerms(hub.url)),
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!made.ok) throw new Error(`${made.step}: ${made.error.message}`);
  return made;
}

// Each worker has a hub of its own, and an export is for one hub.
const workerDir = join(__dirname, "output", `worker-${process.env["TEST_PARALLEL_INDEX"] ?? ""}`);
const buildDir = join(workerDir, "build");
const peopleDir = join(workerDir, "people");
const legalTexts = join(appDir, "..", "mobile", "e2e", "support", "legal-texts");

/**
 * Starts the operations service of test_ops.rs on the database of
 * `hubDatabase`, for staff of the hub with `rootKey`, open to pages of
 * `adminOrigin`. Answers its origin and how to stop it, by its process
 * group, which holds the service under Cargo.
 */
async function startOps(hubDatabase: string, rootKey: string, adminOrigin: string) {
  const databaseUrl = new URL(process.env["DATABASE_URL"] ?? "");
  databaseUrl.pathname = `/${hubDatabase}`;
  const opsBin = process.env["WS_TEST_OPS_BIN"];
  const usePrebuilt = opsBin !== undefined && opsBin !== "";
  const child = spawn(
    usePrebuilt ? opsBin : "cargo",
    usePrebuilt ? [] : ["run", "--quiet", "--locked", "-p", "ws-ops", "--example", "test_ops"],
    {
      cwd: join(appDir, "..", ".."),
      env: {
        ...process.env,
        DATABASE_URL: databaseUrl.href,
        WS_TEST_OPS_HUB_ROOT_KEY: rootKey,
        WS_OPS_ADMIN_ORIGIN: adminOrigin,
      },
      stdio: ["pipe", "pipe", "inherit"],
      detached: true,
    },
  );
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  const stop = async () => {
    child.stdin?.end();
    await exited;
  };
  const line = await new Promise<string>((resolve, reject) => {
    child.once("exit", (code) => reject(new Error(`test_ops exited with ${code}`)));
    if (child.stdout !== null) createInterface({ input: child.stdout }).once("line", resolve);
  });
  const value: unknown = JSON.parse(line);
  const url = typeof value === "object" && value !== null && "url" in value ? value.url : null;
  if (typeof url !== "string" || !/^http:\/\/127\.0\.0\.1:\d+$/.test(url)) {
    await stop();
    throw new Error("test_ops printed no url of 127.0.0.1");
  }
  return { url, stop };
}

/**
 * Exports the admin app for the hub at `hubUrl` and the service at `opsUrl`,
 * and fills in its policy. Exports run one at a time across the workers and
 * with those of the people's app, since they share Metro's cache.
 */
async function buildExport(hubUrl: string, rootKey: string, opsUrl: string): Promise<string> {
  const dir = buildDir;
  mkdirSync(buildsDir, { recursive: true });
  const release = await lock(join(buildsDir, ".lock"));
  try {
    rmSync(dir, { recursive: true, force: true });
    await promisify(execFile)(
      join(appDir, "node_modules", ".bin", "expo"),
      ["export", "--platform", "web", "--output-dir", dir],
      {
        cwd: appDir,
        env: {
          ...process.env,
          EXPO_PUBLIC_HUB_URL: hubUrl,
          EXPO_PUBLIC_HUB_ROOT_KEY: rootKey,
          EXPO_PUBLIC_OPS_URL: opsUrl,
          EXPO_NO_TELEMETRY: "1",
          CI: "1",
        },
      },
    );
  } finally {
    release();
  }
  const scripts = join(dir, "_expo", "static", "js", "web");
  const texts = readdirSync(scripts).map((name) => readFileSync(join(scripts, name), "utf8"));
  if (!texts.some((text) => text.includes(rootKey))) {
    throw new Error(`The export in ${dir} lacks the hub's root key: Metro used a stale cache.`);
  }
  writePolicy(dir, hubUrl, opsUrl);
  return dir;
}

export const test = base.extend<{ people: boolean }, { admin: Admin }>({
  people: [false, { option: true }],
  baseURL: async ({ admin, people }, use) => {
    if (people) await admin.exportPeople();
    await use(people ? admin.peopleUrl : admin.stack.url);
  },
  // The gate and the guard of apps/mobile/e2e, with the service's origin
  // beside the app's and the hub's.
  gate: async ({ admin, people }, use) => {
    const gate = await openGate(origins(admin, people));
    try {
      await use(gate);
    } finally {
      await gate.close();
    }
  },
  guard: async ({ admin, people, gate, requests }, use) => {
    await use(guardFor(gate, origins(admin, people), requests));
  },
  admin: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => {
      const crypto = await loadCrypto();
      const ownerKey = crypto.generateStaffKey();
      // The provider's pages lead back to the people's app, so the hub needs
      // its origin first. The server reads the folder at each request.
      const peopleServer = await serveApp(peopleDir, null);
      // The stand-in reviewer publishes every comment, for the comment case.
      const hub = await startHub({
        ...withHandlers,
        env: {
          WS_TEST_HUB_PAYMENTS: peopleServer.url,
          WS_API_LEGAL_TEXTS_DIR: legalTexts,
          WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText,
          WS_TEST_HUB_REVIEWER: "pass",
          WS_TEST_HUB_PROVES_WEBSITES: "yes",
          WS_TEST_HUB_VOICES: "yes",
          WS_TEST_HUB_PAID_WORK: "yes",
        },
      });
      try {
        const ownerId = hub.firstOwner;
        if (ownerId === null) throw new Error("The test hub enrolled no first owner.");
        const rootKey = Buffer.from(hub.rootKey).toString("base64url");
        // The server reads the folder at each request, so it starts before
        // the export: the service needs the app's origin, the export the
        // service's.
        const server = await serveApp(buildDir, null);
        const ops = await startOps(hub.database, rootKey, server.url).catch(async (error) => {
          await server.close();
          throw error;
        });
        try {
          await buildExport(hub.url, rootKey, ops.url);
          const signer = ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: ownerId });
          const owner = new StaffClient({ baseUrl: hub.url, signer, allowCleartextSigning: true });
          const stack: Stack = {
            url: server.url,
            hubUrl: hub.url,
            hubRootKey: rootKey,
            coreChunk: "",
            messengerChunk: "",
            stop: async () => {},
          };
          /** The id of the open case about the content that `named` accepts. */
          const caseAbout = async (named: (content: ContentRef) => boolean) => {
            const queue = await owner.cases();
            if (!queue.ok) throw new Error(queue.error.message);
            const opened = queue.data.cases.find(({ content }) => named(content));
            if (opened === undefined) throw new Error("The report opened no case.");
            return opened.case_id;
          };
          /** Lodges a complaint through `client`, and answers its id. */
          const lodge = async (
            client: ApiClient,
            body: { case_id: string } | { report_id: string },
            explanation: string,
          ) => {
            const lodged = await client.post("/moderation/complaints", {
              body: { ...body, explanation },
            });
            if (!lodged.ok) throw new Error(lodged.error.message);
            return lodged.data.complaint_id;
          };
          const publish: Admin["publish"] = async (text, pictures = [], keptOut = false) => {
            const handle = `author${randomBytes(4).toString("hex")}`;
            const author = await imageAuthor(crypto, hub, { handle, name: "Author" });
            const published = await author.publish(text, pictures);
            if (published.kind !== "published") throw new Error(`publish: ${published.kind}`);
            const { postId } = published;
            const said = await author.client.put("/posts/{post_id}/collections", {
              path: { post_id: postId },
              body: { kept_out: keptOut },
            });
            if (!said.ok) throw new Error(said.error.message);
            return { author: author.account, postId };
          };
          const report = async (
            text: string,
            notice: Notice,
            pictures: readonly Picture[] = [],
            film?: Film,
            known?: Awaited<ReturnType<typeof imageAuthor>>,
          ): ReturnType<Admin["report"]> => {
            const handle = `author${randomBytes(4).toString("hex")}`;
            const author =
              known ?? (await imageAuthor(crypto, hub, { handle, name: "Case author" }));
            const published = await author.publish(text, pictures, film);
            if (published.kind !== "published") throw new Error(`publish: ${published.kind}`);
            // A moderator sees the post also when only signed-in people may.
            const closed = await author.client.put("/identity/readers", {
              body: { readers: "signed_in" },
            });
            if (!closed.ok) throw new Error(closed.error.message);
            const post = { postIdText: published.postId };
            const reporter = await account(crypto, hub);
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                post_id: post.postIdText,
                category: "other",
                ground: "illegal",
                good_faith: true,
                ...notice,
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const caseId = await caseAbout((content) => content.post_id === post.postIdText);
            const reportId = sent.data.report_id;
            return {
              caseId,
              author: author.account,
              postId: post.postIdText,
              complain: (explanation) => lodge(author.client, { case_id: caseId }, explanation),
              reporterComplains: (explanation) =>
                lodge(reporter.client, { report_id: reportId }, explanation),
              again: (next) => report(next, notice, [], undefined, author),
            };
          };
          const reportComment: Admin["reportComment"] = async (text, words) => {
            const handle = `author${randomBytes(4).toString("hex")}`;
            const author = await imageAuthor(crypto, hub, { handle, name: "Post author" });
            const published = await author.publish(text, []);
            if (published.kind !== "published") throw new Error(`publish: ${published.kind}`);
            const { postId } = published;
            const writer = await account(crypto, hub);
            const comment = writer.session.signComment(fromHex(postId), words, {
              language: "en",
              createdAt: systemClock(),
            });
            const sent = await sendComment({ client: writer.client, comment });
            if (!sent.ok) throw new Error(sent.error.message);
            const reporter = await account(crypto, hub);
            const body = {
              post_id: postId,
              comment_id: comment.commentIdText,
              category: "harassment",
              ground: "guideline",
              explanation: "The comment insults the author.",
            } as const;
            // The hub takes the report once the reviewer has published the comment.
            let tries = 0;
            while (true) {
              const reported = await reporter.client.post("/moderation/reports", { body });
              if (reported.ok) break;
              tries += 1;
              if (tries > 100) throw new Error(reported.error.message);
              await new Promise((resolve) => setTimeout(resolve, 100));
            }
            const caseId = await caseAbout(
              (content) => content.comment_id === comment.commentIdText,
            );
            return {
              caseId,
              postId,
              author: author.account,
              writer: writer.session.accountText,
              complain: (explanation) => lodge(writer.client, { case_id: caseId }, explanation),
            };
          };
          const reportStory: Admin["reportStory"] = async (shown) => {
            const author = await account(crypto, hub);
            const reporter = await account(crypto, hub);
            const storyId =
              "file" in shown
                ? await filmStory(crypto, author, shown)
                : await imageStory(crypto, author, shown, reporter.session.accountText);
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                story_id: storyId,
                category: "harassment",
                ground: "guideline",
                explanation: "The story mocks a person.",
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const caseId = await caseAbout((content) => content.story_id === storyId);
            return {
              caseId,
              author: author.session.accountText,
              reporter: reporter.session.accountText,
              complain: (explanation) => lodge(author.client, { case_id: caseId }, explanation),
            };
          };
          const reportProfile: Admin["reportProfile"] = async (words) => {
            const owned = await account(crypto, hub);
            const { accountText } = owned.session;
            const save = async (body: SavedWords) => {
              const saved = await owned.client.put("/profiles/me", { body });
              if (!saved.ok) throw new Error(saved.error.message);
            };
            await save(words);
            const reporter = await account(crypto, hub);
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                account: accountText,
                category: "violence_or_threat",
                ground: "guideline",
                explanation: "The profile mocks my name.",
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const caseId = await caseAbout(
              ({ kind, author }) => kind === "profile" && author === accountText,
            );
            return {
              caseId,
              account: accountText,
              save,
              complain: (explanation) => lodge(owned.client, { case_id: caseId }, explanation),
            };
          };
          const reportOrganisation: Admin["reportOrganisation"] = async (words) => {
            const owned = await account(crypto, hub);
            const id = await createOrganisation(owned.client, words);
            const reporter = await account(crypto, hub);
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                organisation_id: id,
                category: "fraud",
                ground: "guideline",
                explanation: "They take money and send nothing.",
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const caseId = await caseAbout((content) => content.organisation_id === id);
            return {
              caseId,
              moveTo: async (website) => {
                const moved = await owned.client.put("/organisations/{id}/website", {
                  path: { id },
                  body: { website },
                });
                if (!moved.ok) throw new Error(moved.error.message);
              },
              complain: (explanation) => lodge(owned.client, { case_id: caseId }, explanation),
              isPublic: async () =>
                (await reporter.client.get("/organisations/{id}", { path: { id } })).ok,
            };
          };
          const reportMessages: Admin["reportMessages"] = async () => {
            const [writer, reporter] = [await account(crypto, hub), await account(crypto, hub)];
            const open = ({ client, session }: typeof writer) =>
              Messages.open({
                ...{ crypto, client, session, viewer: crypto.createViewerState(hub.rootKey) },
                store: new MemoryMessageStore(),
              });
            const [own, theirs] = [await open(writer), await open(reporter)];
            const sync = async () => {
              for (const device of [theirs, own, theirs]) {
                const error = await device.sync();
                if (error !== null) throw new Error(error.message);
              }
            };
            await sync();
            const started = await own.start(reporter.session.accountText);
            if (!started.ok) throw new Error("The conversation did not start.");
            const { id } = started;
            /** Sends `text` in answer to line `to`, and answers its number. */
            const say = async (from: Messages, text: string, to?: number) => {
              const [line] = to === undefined ? [] : await from.lines(id, to, to);
              const known = line?.kind === "message" && line.id !== null;
              await from.send(id, text, known ? { id: line.id, account: line.account } : null);
              await sync();
            };
            await say(own, "Look outside.");
            await say(theirs, "Who are you?");
            await say(own, "I am at your door.", 1);
            await say(own, "You know me.", 2);
            const lines = await theirs.lines(id, 1, 4);
            const messages = theirs.reported(lines.filter((_, place) => place !== 1));
            if (messages === null) throw new Error("A message cannot be reported.");
            const { accountText } = writer.session;
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                ...{ account: accountText, group_id: id, messages },
                category: "harassment",
                ground: "guideline",
                explanation: "They stand at my door.",
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const caseId = await caseAbout(
              ({ kind, author }) => kind === "messages" && author === accountText,
            );
            return {
              caseId,
              account: accountText,
              hidden: [id, reporter.session.accountText, "Who are you?"],
              warnedFor: async () => {
                const read = await writer.client.get("/moderation/statements");
                if (!read.ok) throw new Error(read.error.message);
                const warnings = read.data.message_statements ?? [];
                return warnings.map((one) => (one.messages ?? []).map(({ text }) => text));
              },
            };
          };
          const reports = {
            publish,
            report,
            reportComment,
            reportStory,
            reportProfile,
            reportOrganisation,
            reportMessages,
          };
          let exported: Promise<void> | undefined;
          const exportPeople = () => {
            exported ??= (async () => {
              rmSync(peopleDir, { recursive: true, force: true });
              await buildPeopleExport({
                rootKey,
                hubUrl: hub.url,
                ownComputer: false,
                pages: true,
                collaborations: true,
                dir: peopleDir,
              });
            })();
            return exported;
          };
          const urls = { opsUrl: ops.url, peopleUrl: peopleServer.url };
          await use({ owner, ownerId, stack, exportPeople, ...urls, ...reports });
        } finally {
          await ops.stop();
          await server.close();
        }
      } finally {
        await peopleServer.close();
        await hub.stop();
      }
    },
    { scope: "worker", timeout: 300_000 },
  ],
  stack: [async ({ admin }, use) => use(admin.stack), { scope: "worker" }],
});

/** The origins the page may reach: the app's, the hub's, the operations service's, and that of the people's app. */
function origins(admin: Admin, people: boolean): string[] {
  const urls = [admin.stack.url, admin.stack.hubUrl, admin.opsUrl];
  return [...urls, ...(people ? [admin.peopleUrl] : [])].map((url) => new URL(url).origin);
}

export { expect } from "../../mobile/e2e/fixtures";
