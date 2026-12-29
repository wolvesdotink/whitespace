// readAccountStories on an image story: checked hints returned, various
// delisted shapes, and malformed hints; and the story a moderation case
// names, as its moderator reads it.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  type Clock,
  CryptoError,
  loadCrypto,
  readAccountStories,
  readDeviceStories,
  StaffClient,
  toBase64Url,
  toHex,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { loadFixture, type PublishedStory } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

const fixed: Clock = () => f.now;

function ready(): ViewerState {
  const state = crypto.createViewerState(f.hubRootKey, fixed);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate);
  state.pinRootKey(f.account, f.rootKeyStatement, []);
  return state;
}

const account = "ac".repeat(16);

function storyResponse(
  s: PublishedStory,
  overrides: { delisted?: unknown; display_hints?: unknown },
) {
  return {
    stories: [
      {
        story_id: s.storyIdText,
        story: toBase64Url(s.story),
        publication: toBase64Url(s.record),
        manifest: toBase64Url(s.manifest),
        delisted: "delisted" in overrides ? overrides.delisted : [],
        display_hints: "display_hints" in overrides ? overrides.display_hints : [],
      },
    ],
    directory: {
      hub_key_certificates: f.hubKeyCertificates.map(toBase64Url),
      key_standings: [toBase64Url(s.standing)],
    },
    rule: "newest_first",
  };
}

function mockClient(body: unknown) {
  const headers = { "content-type": "application/json" };
  const fetch: FetchFunction = async () =>
    new Response(JSON.stringify(body), { status: 200, headers });
  return createApiClient({ baseUrl: "https://hub.example", fetch, signer: () => "c2ln" });
}

const validHint = {
  original: f.imageStory.imageOriginal,
  width: 1080,
  height: 1920,
  blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj",
  dominant_colour: "#a1b2c3",
  luminance: 500,
};

test.each([
  {
    label: "checked hints returned",
    delisted: [],
    display_hints: [validHint],
    expect: { stories: 1, failed: 0, delisted: 0, hintsPresent: true },
  },
  {
    label: "hints for another original give null",
    delisted: [],
    display_hints: [{ ...validHint, original: "00".repeat(33) }],
    expect: { stories: 1, failed: 0, delisted: 0, hintsPresent: false },
  },
  {
    label: "malformed hints give null",
    delisted: [],
    display_hints: [{ ...validHint, blurhash: 42 }],
    expect: { stories: 1, failed: 0, delisted: 0, hintsPresent: false },
  },
  {
    label: "null display_hints give null",
    delisted: [],
    display_hints: null,
    expect: { stories: 1, failed: 0, delisted: 0, hintsPresent: false },
  },
  {
    label: "delisted original in uppercase withholds",
    delisted: [f.imageStory.imageOriginal.toUpperCase()],
    display_hints: [],
    expect: { stories: 0, failed: 0, delisted: 1, hintsPresent: false },
  },
  {
    label: "delisted naming another object shows the story",
    delisted: ["00".repeat(33)],
    display_hints: [],
    expect: { stories: 1, failed: 0, delisted: 0, hintsPresent: false },
  },
  {
    label: "delisted that is not an array counts failed",
    delisted: "not-an-array",
    display_hints: [],
    expect: { stories: 0, failed: 1, delisted: 0, hintsPresent: false },
  },
  {
    label: "delisted with a non-string counts failed",
    delisted: [123, null],
    display_hints: [],
    expect: { stories: 0, failed: 1, delisted: 0, hintsPresent: false },
  },
])(
  "readAccountStories on an image story: $label",
  async ({ delisted, display_hints, expect: e }) => {
    const viewer = ready();
    const body = storyResponse(f.imageStory, { delisted, display_hints });
    const client = mockClient(body);
    const result = await readAccountStories({ client, viewer, account });
    if (!result.ok) throw new Error("expected ok");
    expect(result.stories.length).toBe(e.stories);
    expect(result.failed).toBe(e.failed);
    expect(result.delisted).toBe(e.delisted);
    if (e.stories > 0) {
      const shown = result.stories[0];
      if (shown === undefined) throw new Error("no story");
      expect(shown.story.storyIdText).toBe(f.imageStory.storyIdText);
      expect(shown.displayHints !== null).toBe(e.hintsPresent);
    }
  },
);

test("readAccountStories gives the hub's mark of an advertisement, and says that a story has none", async () => {
  const { stories, ...page } = storyResponse(f.imageStory, {});
  for (const said of [{ marked_as_ad: true }, {}]) {
    const client = mockClient({ ...page, stories: stories.map((one) => ({ ...one, ...said })) });
    const list = await readAccountStories({ client, viewer: ready(), account });
    expect(list).toMatchObject({ stories: [{ markedAsAd: "marked_as_ad" in said }] });
  }
});

test("readAccountStories gives who paid by the hub's word, and nobody for what is no id", async () => {
  const { stories, ...page } = storyResponse(f.imageStory, {});
  const paid = async (paid_by?: unknown) => {
    const client = mockClient({ ...page, stories: stories.map((one) => ({ ...one, paid_by })) });
    const list = await readAccountStories({ client, viewer: ready(), account });
    return list.ok && list.stories.map(({ paidBy }) => paidBy);
  };
  expect(await paid("ab".repeat(16))).toEqual(["ab".repeat(16)]);
  expect(await paid()).toEqual([null]);
  expect(await paid("../x")).toEqual([null]);
});

test("readAccountStories names a story this version cannot show, apart from failed ones", async () => {
  const viewer = ready();
  jest.spyOn(viewer, "verifyStory").mockImplementation(() => {
    throw new CryptoError("unsupported_block");
  });
  const client = mockClient(storyResponse(f.imageStory, {}));
  const list = await readAccountStories({ client, viewer, account });
  const unsupported = [f.imageStory.storyIdText];
  expect(list).toEqual({ ok: true, stories: [], failed: 0, delisted: 0, unsupported });
});

test("readDeviceStories names a story it cannot show only by its own id and only for the device that signed it", async () => {
  const viewer = ready();
  jest.spyOn(viewer, "verifyStory").mockImplementation(() => {
    throw new CryptoError("unsupported_block");
  });
  const { story, storyIdText: own } = f.imageStory;
  const signer = toHex(story.subarray(6, 38));
  const read = async (device: string, story_id: string) => {
    const { stories, ...page } = storyResponse(f.imageStory, {});
    const client = mockClient({ ...page, stories: stories.map((one) => ({ ...one, story_id })) });
    const list = await readDeviceStories({ crypto, client, viewer, account, device });
    return list.ok && [list.unsupported, list.failed];
  };
  expect(await read(signer, own)).toEqual([[own], 0]);
  expect(await read("ab".repeat(32), own)).toEqual([[], 1]);
  expect(await read(signer, "01".repeat(33))).toEqual([[], 1]);
});

const ended = 86_400;
const served = (over: object = {}) => ({
  author: account,
  state: "ended",
  story: toBase64Url(f.imageStory.story),
  record: toBase64Url(f.imageStory.record),
  manifest: toBase64Url(f.imageStory.manifest),
  delisted: [f.imageStory.imageOriginal],
  directory: storyResponse(f.imageStory, {}).directory,
  ...over,
});
test.each([
  {
    label: "a story, after its end",
    shown: true,
    answer: { marked_as_ad: true, paid_by: "0b".repeat(16) },
  },
  { label: "another story than the case's", storyId: "01".repeat(33) },
  { label: "a story without its manifest", answer: { manifest: null } },
  { label: "a story of a deleted account", author: null },
])("a moderator's read of $label", async (row) => {
  const viewer = crypto.createViewerState(f.hubRootKey, () => unixSeconds(f.now + ended));
  const directory = mockClient({ statement: toBase64Url(f.rootKeyStatement) });
  const body = served(row.answer);
  const fetch: FetchFunction = async () => Response.json(body);
  const signer = crypto
    .generateStaffKey()
    .staffSigner({ hubRootKey: f.hubRootKey, staffId: "5f".repeat(16) });
  const read = await new StaffClient({ baseUrl: "https://hub.example", signer, fetch }).caseStory({
    caseId: "9a".repeat(16),
    storyId: row.storyId ?? f.imageStory.storyIdText,
    author: row.author === undefined ? account : row.author,
    viewer,
    directory,
  });
  if (!read.ok) throw new Error(read.error.message);
  expect([read.state, read.delisted]).toEqual(["ended", [f.imageStory.imageOriginal]]);
  expect(read.markedAsAd).toBe(row.shown === true);
  expect(read.paidBy).toBe(row.answer?.paid_by);
  expect(read.story?.storyIdText).toBe(row.shown ? f.imageStory.storyIdText : undefined);
});
