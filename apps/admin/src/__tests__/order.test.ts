import { ApiNetworkError, ApiProblem } from "@whitespace/api-client";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  linesOf,
  namedBy,
  sentOf,
  timeIn,
  wrongIn,
} from "../moderation/order";

const post = "01".repeat(33);
const comment = "02".repeat(33);
const page = "03".repeat(16);
const app = "https://example.org";

test.each([
  [`${app}/post-comments/${post}`, { post_id: post }],
  [`${app}/likes/${post}?from=x`, { post_id: post }],
  [`${app}/post-comments/${post}?comment=${comment}`, { post_id: post, comment_id: comment }],
  [`${app}/u/@Moss.Eater`, { handle: "moss.eater" }],
  [`${app}/organisation-page/${page}`, { organisation_id: page }],
  [`${app}/project/${page}`, { project_id: page }],
  [`${app}/report/story/${post}`, { story_id: post }],
  [`${app}/report/profile/${page}`, { account: page }],
  [`${app}/report/organisation/${page}`, { organisation_id: page }],
  [`${app}/post-comments/${post}?comment=1`, null],
  [`${app}/post-comments/${post}/more`, null],
  [`${app}/u/%40moss`, { handle: "moss" }],
  [`${app}/u/%E0%A4%A`, null],
  [`${app}/project/${post}`, null],
  [`${app}/inbox`, null],
  [`javascript:/post-comments/${post}`, null],
  [post, null],
])("the address %s names what an order can name, or nothing", (address, expected) => {
  expect(namedBy(address)).toEqual(expected);
});

test("a time is read on this device's clock, and one that does not exist is not", () => {
  expect(timeIn(" 2026-01-31 14:05 ")).toBe(new Date(2026, 0, 31, 14, 5).getTime() / 1000);
  for (const text of ["2026-02-30 14:05", "2026-01-31 24:05", "31.01.2026 14:05", ""]) {
    expect(timeIn(text)).toBeNull();
  }
});

const draft: Draft = {
  ...EMPTY_DRAFT,
  kind: "terrorist",
  authority: " Office ",
  country: "de",
  reference: "AO-1",
  legalBasis: "Article 3",
  received: "2026-01-31 14:05",
  links: `\n${app}/u/moss\n${app}/project/${page}\n`,
  territory: "The Union",
  redress: "A court",
};

test("the body holds the order as the hub takes it, and leaves out what its kind has not", () => {
  expect(linesOf(draft.links)).toHaveLength(2);
  const content = [{ account: page }, { project_id: page }];
  const order = {
    kind: "terrorist",
    authority: "Office",
    country: "DE",
    cross_border: false,
    reference: "AO-1",
    legal_basis: "Article 3",
    received_at: timeIn(draft.received),
    territory: "The Union",
    redress: "A court",
  };
  const other: Draft = { ...draft, category: "hate", deadline: "2026-02-01 14:05" };
  expect(bodyOf(other, content)).toEqual({ order, content });
  expect(bodyOf({ ...other, kind: "content" }, content)).toEqual({
    order: { ...order, kind: "content", category: "hate", deadline_at: timeIn(other.deadline) },
    content,
  });
});

test("the form names each field that stops the question, in its order", () => {
  expect(wrongIn(draft)).toEqual([]);
  expect(wrongIn(EMPTY_DRAFT)).toEqual([
    ...["kind", "authority", "country", "reference", "legalBasis", "received", "links"],
    ...["territory", "redress"],
  ]);
  expect(wrongIn({ ...draft, kind: "content", deadline: "soon" })).toEqual([
    "deadline",
    "category",
  ]);
  expect(wrongIn({ ...draft, links: `${draft.links}${app}/inbox` })).toEqual(["links"]);
});

test("the hub's answer goes to the field it names, or says what happened", () => {
  const none = { type: "about:blank", title: null, detail: null, instance: null };
  const problem = (code: string, status: number, pointer: string | null = null) => {
    const members = { ...none, block: null, objects: null, code, pointer };
    return new ApiProblem(status, members, {}, new Headers());
  };
  expect(sentOf(problem("invalid_order", 422, "/order/received_at"))).toEqual({
    kind: "field",
    field: "received",
  });
  expect(sentOf(problem("order_entered", 409))).toEqual({
    kind: "refused",
    refusal: "orders.entered_before",
    certain: true,
  });
  expect(sentOf(new ApiNetworkError(false))).toEqual({ kind: "lost" });
});
