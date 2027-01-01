// The requests to work together, sent and received: what each says and what
// its person can do about it.

import { createApiClient } from "@whitespace/api-client";
import { unixSecondsFromMillis, type VerifiedStory } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import {
  type CollaborationRequest,
  collaborationsApi,
  type EndedRequest,
} from "../collaborations/api";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { ReportScreen } from "../report/ReportScreen";
import { problem } from "../testing/fakeHub";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NOA = "c".repeat(32);
const DAY = 86_400;
const SENT = Date.UTC(2027, 0, 15) / 1000;

const AT = unixSecondsFromMillis(1000);
const TOLD: VerifiedStory = {
  ...{
    storyIdText: "3",
    accountText: MIRA,
    language: null,
    paidPartnership: false,
    cameBackAt: null,
  },
  ...{ createdAt: AT, receivedAt: AT, publishedAt: AT, expiresAt: AT },
  ...{ content: { kind: "text", text: "Now." }, words: null, mentioned: null, hasMention: false },
};

function request(id: string, account: string | null, title: string): CollaborationRequest {
  return {
    id: id.repeat(32),
    account,
    title,
    brief: `What ${title} is about.`,
    state: "open",
    sent_at: SENT,
    expires_at: SENT + 30 * DAY,
  };
}

/** A hub on which Mira asked the own account, and the own account asked Noa. */
function hub(
  received: CollaborationRequest[] = [request("1", MIRA, "Night Shift")],
  sent: CollaborationRequest[] = [request("2", NOA, "Slow Radio")],
  ended: EndedRequest[] = [],
) {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [NOA, profileOf(NOA, "noa", "Noa")],
    ]),
    collaborations: { received, sent, ended },
  });
}

async function open(memory: ReturnType<typeof hub>) {
  await renderScreens(memory.api, {
    index: () => <RequestsScreen api={memory.api} />,
    "post-comments/[post]": () => null,
    "report/request/[request]": () => (
      <ReportScreen api={memory.api} subject={{ kind: "request", request: "4".repeat(32) }} />
    ),
  });
  await screen.findByText(en["collaborations.sent.title"]);
}

const accept = `Accept the request ${inSentence("Night Shift")}`;
const decline = `Decline the request ${inSentence("Night Shift")}`;
const takeBack = `Take back the request ${inSentence("Slow Radio")}`;
const button = (name: string) => screen.queryByRole("button", { name });
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const confirm = async (label: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name: label }));

it("shows who asked for what, and who was asked, each with the end of its time", async () => {
  await open(hub());
  const [received, sent] = await screen.findAllByTestId("request");
  if (received === undefined || sent === undefined) throw new Error("a request is missing");
  expect(received).toHaveTextContent(/Night Shift.*January 15, 2027 by.*Mira/);
  expect(received).toHaveTextContent(/What Night Shift is about.*It ends on February 14, 2027/);
  expect(sent).toHaveTextContent(/Slow Radio.*January 15, 2027 to.*Noa/);
  expect(within(sent).queryByRole("button", { name: /Accept|Decline/ })).toBeNull();
});

it("shows the numbers that came with a request as those Whitespace counted when it was sent", async () => {
  const post_id = `1220${"a".repeat(62)}`;
  const figures = { followers: 1200, posts: [{ post_id, likes: 1, views: 340 }] };
  await open(hub([{ ...request("1", MIRA, "Night Shift"), figures }]));
  const [received, sent] = await screen.findAllByTestId("request");
  if (received === undefined || sent === undefined) throw new Error("a request is missing");
  expect(within(received).getByTestId("request-figures")).toHaveTextContent(
    /^Counted by Whitespace on January 15, 2027.*1,200 followers.*Post 1: 1 like, 340 views/,
  );
  const post = `Open the post: number 1 from the request ${inSentence("Night Shift")}`;
  expect(within(sent).queryByTestId("request-figures")).toBeNull();
  await fireEvent.press(within(received).getByRole("link", { name: post }));
  expect(screen).toHavePathname(`/post-comments/${post_id}`);
});

it("accepts a request at once, and says so in its place", async () => {
  const memory = hub();
  await open(memory);
  await press(accept);
  expect(await screen.findByText(en["collaborations.state.accepted"])).toBeOnTheScreen();
  expect(button(accept)).toBeNull();
  expect(button(decline)).toBeNull();
  expect(memory.count(`POST /collaborations/requests/${"1".repeat(32)}/accept`)).toBe(1);
});

it("declines a request after a question that says what the other person reads", async () => {
  const memory = hub();
  await open(memory);
  await press(decline);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /from .*Mira.*They read that you declined/,
  );
  expect(memory.count("POST")).toBe(0);
  await confirm(en["collaborations.decline"]);
  expect(await screen.findByText(en["collaborations.state.declined"])).toBeOnTheScreen();
  expect(button(accept)).toBeNull();
});

it("takes a sent request back after a question, and off the list", async () => {
  const memory = hub();
  await open(memory);
  await press(takeBack);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(/Noa.*after 7 days/);
  await confirm(en["collaborations.takeBack"]);
  expect(await screen.findByText(en["collaborations.sent.empty"])).toBeOnTheScreen();
  expect(memory.count("DELETE")).toBe(1);
});

it("shows the hub's answer after a request ended meanwhile, and does not send it again", async () => {
  const memory = hub();
  memory.queue("answerRequest", refused({ kind: "unreachable" }));
  memory.queue("answerRequest", refused({ kind: "collaboration", code: "request_not_found" }));
  await open(memory);
  memory.world.collaborations.received = [];
  await press(accept);
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["collaborations.error.gone"])).toBeOnTheScreen();
  expect(await screen.findByText(en["collaborations.received.empty"])).toBeOnTheScreen();
  expect(button(en["common.tryAgain"])).toBeNull();
});

it("offers to send the same again after a lost answer, and reads what the hub has", async () => {
  const memory = hub();
  memory.queue("takeBackRequest", refused({ kind: "unreachable" }));
  await open(memory);
  await press(takeBack);
  await confirm(en["collaborations.takeBack"]);
  await waitFor(() => expect(button(takeBack)).toBeNull());
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(button(en["common.tryAgain"])).toBeNull());
  expect(memory.count("DELETE")).toBe(2);
});

it("keeps a request whose other account is deleted, without its words", async () => {
  const gone = { ...request("3", null, ""), brief: "", state: "accepted" as const };
  await open(hub([gone]));
  const [received] = await screen.findAllByTestId("request");
  expect(received).toHaveTextContent(
    new RegExp(`${en["collaborations.wordsDeleted"]}.*${en["money.list.deleted"]}`),
  );
});

it("says of an accepted request whether both sides signed the terms", async () => {
  const of = (id: string, agreed: boolean) => ({
    ...request(id, MIRA, "Night Shift"),
    state: "accepted" as const,
    ...(agreed && { agreed }),
  });
  await open(hub([of("1", true), of("3", false)], []));
  const [signed, unsigned] = await screen.findAllByTestId("request");
  expect(signed).toHaveTextContent(new RegExp(en["collaborations.state.agreed"]));
  expect(unsigned).toHaveTextContent(new RegExp(en["collaborations.state.accepted"]));
  expect(unsigned).not.toHaveTextContent(/signed/);
});

it("says that a request was removed, not by whom, and still leads to its terms", async () => {
  const of = (id: string, account: string) => ({
    ...request(id, account, ""),
    brief: "",
    state: "accepted" as const,
    removed: true,
  });
  await open(hub([of("1", MIRA)], [of("2", NOA)]));
  const panels = await screen.findAllByTestId("request");
  expect(panels).toHaveLength(2);
  for (const panel of panels) {
    expect(panel).toHaveTextContent(new RegExp(`^${en["collaborations.removedTitle"]}`));
    expect(panel).toHaveTextContent(new RegExp(en["collaborations.removed"]));
    const links = within(panel).getAllByRole("link");
    expect(links.map((link) => link.props["accessibilityLabel"])).toEqual([
      expect.anything(),
      `Read the terms: ${inSentence(en["collaborations.removedTitle"])}`,
    ]);
  }
});

const report = (title: string) => `Report the request ${inSentence(title)}`;

it("reads what ended once somebody opens that, and offers only to report it", async () => {
  const ended = { id: "4".repeat(32), account: MIRA, title: "Old Mill", brief: "The wheel." };
  const memory = hub(undefined, undefined, [{ ...ended, sent_at: SENT }]);
  await open(memory);
  expect(memory.count("GET /collaborations/requests/ended")).toBe(0);
  await press(en["collaborations.ended.open"]);
  const panel = await screen.findByTestId("ended-request");
  expect(panel).toHaveTextContent(/^Old Mill.*January 15, 2027 by.*Mira.*The wheel\.Report$/);
  expect(within(panel).queryByRole("button")).toBeNull();
  await fireEvent.press(within(panel).getByRole("link", { name: report("Old Mill") }));
  // What the person has to know before they send it.
  expect(await screen.findByText(en["report.requestIntro"])).toBeOnTheScreen();
  expect(screen.getByText(en["report.requestNotice"])).toBeOnTheScreen();
  expect(memory.count("POST")).toBe(0);
});

it("offers to report a request from somebody else, not one of the own", async () => {
  await open(hub());
  expect(await screen.findByRole("link", { name: report("Night Shift") })).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: report("Slow Radio") })).toBeNull();
});

it("reads who may ask once somebody opens that, and saves a choice at once", async () => {
  const memory = hub();
  await open(memory);
  expect(memory.count("GET /collaborations/requests-from")).toBe(0);
  await press(en["collaborations.from.open"]);
  const now = await screen.findByTestId("requests-from-now");
  expect(now).toHaveTextContent(en["collaborations.fromNow.verified_organisations"]);
  await press(en["collaborations.from.nobody"]);
  await waitFor(() =>
    expect(screen.getByTestId("requests-from-now")).toHaveTextContent(
      en["collaborations.fromNow.nobody"],
    ),
  );
  expect(memory.count("PUT /collaborations/requests-from nobody")).toBe(1);
});

it.each([
  ["everyone", 1],
  ["verified_organisations", 0],
] as const)(
  "says %s, pressed before the hub said who may ask, and saves it unless it holds",
  async (wanted, saves) => {
    const memory = hub();
    let answer = (_: { ok: true; value: string }) => {};
    const held = new Promise<{ ok: true; value: string }>((resolve) => {
      answer = resolve;
    });
    memory.queue("readRequestsFrom", held);
    await open(memory);
    await press(en["collaborations.from.open"]);
    await press(en[`collaborations.from.${wanted}`]);
    // One request at a time: the choice waits.
    expect(memory.count("PUT")).toBe(0);
    answer({ ok: true, value: "verified_organisations" });
    const now = await screen.findByTestId("requests-from-now");
    expect(now).toHaveTextContent(en[`collaborations.fromNow.${wanted}`]);
    expect(memory.count("PUT")).toBe(saves);
    expect(screen.getByTestId("announcements", { includeHiddenElements: true })).toHaveTextContent(
      en[`collaborations.fromNow.${wanted}`],
    );
  },
);

it("says that a change of who may ask failed, and shows what still holds", async () => {
  const memory = hub();
  memory.queue("setRequestsFrom", refused({ kind: "unexpected" }));
  await open(memory);
  await press(en["collaborations.from.open"]);
  await screen.findByTestId("requests-from-now");
  await press(en["collaborations.from.everyone"]);
  expect(await screen.findByText(en["problem.unexpected"])).toBeOnTheScreen();
  expect(screen.getByTestId("requests-from-now")).toHaveTextContent(
    en["collaborations.fromNow.verified_organisations"],
  );
});

it.each([
  ["the account", null, ""],
  ["an organisation", "d".repeat(32), `organisation=${"d".repeat(32)}`],
])("asks the hub for each list and change by its own route, for %s", async (_, by, signed) => {
  const asked: string[] = [];
  const sent: unknown[] = [];
  const own = collaborationsApi(
    createApiClient({
      baseUrl: "https://hub.example",
      signer: () => "AAAA",
      fetch: async (url, init) => {
        asked.push(`${init?.method} ${String(url).replace("https://hub.example", "")}`);
        const requests = [request("1", MIRA, "Night Shift")];
        const page = {
          requests,
          next_cursor: "older",
          requests_from: "following",
          reachable: true,
          parts: [{ drafts: [{ id: "3", live_at: 1 }, { id: "4" }] }],
        };
        const { pathname } = new URL(String(url));
        if (pathname === "/collaborations/requests")
          sent.push(await new Response(init?.body).json());
        if (/requests$|approval$|changes$|figures$|^.posts/.test(pathname)) {
          const { status, body } = pathname.startsWith("/posts")
            ? problem(409, "page_not_public")
            : pathname.includes("/3/") || (sent.length > 1 && pathname.endsWith("requests"))
              ? problem(404, "post_not_found")
              : problem(422, "not_reachable");
          return new Response(JSON.stringify(body), {
            status,
            headers: { "Content-Type": "application/problem+json" },
          });
        }
        return init?.method === "GET"
          ? new Response(JSON.stringify(page), { headers: { "Content-Type": "application/json" } })
          : new Response(null, { status: 204 });
      },
    }),
    {
      verifyFigures: () => null,
      readTerms: async (id, organisation) => {
        asked.push(`terms of ${id} for ${organisation}`);
        return refused({ kind: "unreachable" });
      },
      readDraft: async ({ draft }, organisation) => {
        asked.push(`${draft} for ${organisation}`);
        return refused({ kind: "unreachable" });
      },
      publishStory: async (_, organisation) => {
        asked.push(`a story for ${organisation}`);
        return refused({ kind: "mention_refused" });
      },
      signTerms: async (id, side, _, organisation) => {
        asked.push(`${side} signs ${id} for ${organisation}`);
        return refused({ kind: "unexpected" });
      },
    },
  );
  const api = own.of(by);
  const first = await api.readRequests("received", null);
  expect(first).toMatchObject({ ok: true, value: { nextCursor: "older" } });
  await api.readRequests("sent", "older");
  expect(await api.readEndedRequests("older")).toMatchObject({ value: { nextCursor: "older" } });
  expect(await api.readRequestsFrom()).toEqual({ ok: true, value: "following" });
  expect(await api.setRequestsFrom("nobody")).toEqual({ ok: true, value: "nobody" });
  expect(await api.readMayAsk(MIRA)).toEqual({ ok: true, value: true });
  const words = { title: "Night Shift", brief: "The harbour." };
  const asks = { account: MIRA, ...words, creationKey: "k" };
  const none = { followers: false, postIds: [] };
  const some = { followers: false, postIds: ["1220"] };
  for (const [figures, code] of [
    [none, "cannot_ask"],
    [some, "post_not_found"],
  ] as const)
    expect(await api.sendRequest({ ...asks, figures })).toMatchObject({
      problem: { kind: "collaboration", code },
    });
  const body = { account: MIRA, ...words, creation_key: "k" };
  expect(sent).toEqual([body, { ...body, figures: { followers: false, post_ids: ["1220"] } }]);
  await api.answerRequest("1", "accept");
  await api.answerRequest("1", "decline");
  await api.takeBackRequest("1");
  await api.readTerms("1".repeat(32));
  const parts = [{ kind: "post", by: "first", last_day: 20_828, shows: "The loft." }] as const;
  const limits = { answer_days: 7, change_rounds: 2, public_days: 90, shares_figures: true };
  const terms = { title: "Night Shift", agreed: "", note: "", owner: "first" } as const;
  await api.writeTerms("1", { number: 1, ...limits, ...terms, parts: [...parts] });
  const nothing = { first: null, second: null };
  const missing = { first: "missing", second: "missing" } as const;
  const version = { number: 1, writtenBy: "first", writtenAt: 1, note: "", terms: null } as const;
  await api.signTerms("1", "second", {
    ...version,
    bytes: new Uint8Array(),
    signatures: missing,
    signers: nothing,
    cameBackAt: nothing,
  });
  await api.readParts("1");
  await api.takeBackMoney("1", 2, 0);
  await api.objectToPart("1", "9", "Too dark.");
  await api.answerObjection("1", "9", "As agreed.");
  await api.readDraft({ request: "1", draft: "2", author: MIRA });
  const unreachable = { problem: { code: "draft_not_reachable" } };
  expect(await api.approveDraft("1", "2")).toMatchObject(unreachable);
  expect(await api.askForChanges("1", "2", "Darker.")).toMatchObject(unreachable);
  for (const [draft, code] of [
    ["2", "figures_not_reachable"],
    ["3", "part_post_gone"],
  ] as const)
    expect(await api.shareFigures("1", draft)).toMatchObject({ problem: { code } });
  // The post itself names the organisation it is by.
  const post = { id: "2", kind: "text", author: MIRA, parts: [], language: null } as const;
  const signature = {
    cameBackAt: null,
    paidPartnership: false,
    publishedAt: 1,
    envelope: "signed",
    playable: true,
    held: null,
  } as const;
  expect(await api.publishDraft("1", { ...post, ...signature })).toMatchObject({
    problem: { kind: "voice", why: "not_public" },
  });
  // Its answer was lost before, or somebody did not approve it.
  const story = { kind: "story", content: null, shows: TOLD, playable: true, held: null } as const;
  expect(await api.publishDraft("1", { ...story, id: "3" })).toEqual({ ok: true, value: null });
  expect(await api.publishDraft("1", { ...story, id: "4" })).toMatchObject({
    problem: { code: "story_mention_refused" },
  });
  // An address somebody typed: no request carries it.
  expect(await api.readTerms("../me")).toMatchObject({ problem: { code: "request_not_found" } });
  const at = (path: string) => (signed === "" ? path : `${path}?${signed}`);
  const older = signed === "" ? "?cursor=older" : `?${signed}&cursor=older`;
  expect(asked).toEqual([
    at("GET /collaborations/requests/received"),
    `GET /collaborations/requests/sent${older}`,
    `GET /collaborations/requests/ended${older}`,
    at("GET /collaborations/requests-from"),
    at("PUT /collaborations/requests-from"),
    at(`GET /collaborations/reach/${MIRA}`),
    at("POST /collaborations/requests"),
    at("POST /collaborations/requests"),
    at("POST /collaborations/requests/1/accept"),
    at("POST /collaborations/requests/1/decline"),
    at("DELETE /collaborations/requests/1"),
    `terms of ${"1".repeat(32)} for ${by}`,
    at("POST /collaborations/requests/1/terms"),
    `second signs 1 for ${by}`,
    at("GET /collaborations/requests/1/parts"),
    at("POST /collaborations/requests/1/parts/return"),
    at("POST /collaborations/requests/1/objections"),
    at("POST /collaborations/requests/1/objections/answer"),
    `2 for ${by}`,
    at("POST /collaborations/requests/1/drafts/2/approval"),
    at("POST /collaborations/requests/1/drafts/2/changes"),
    at("POST /collaborations/requests/1/drafts/2/figures"),
    at("POST /collaborations/requests/1/drafts/3/figures"),
    "PUT /posts/2",
    ...[1, 2].flatMap(() => [`a story for ${by}`, at("GET /collaborations/requests/1/parts")]),
  ]);
});
