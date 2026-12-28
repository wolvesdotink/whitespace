import { answerIn, answerStateOf, claimsAbsence } from "../moderation/answer";
import type { OrderView } from "../moderation/words";

const post = "01".repeat(33);
const at = Date.UTC(2026, 0, 31, 14, 5) / 1000;
const id = "0a".repeat(16);

function view(kind: OrderView["order"]["kind"], content: OrderView["content"]): OrderView {
  const order = {
    kind,
    authority: "Office of the Interior",
    country: "DE",
    cross_border: false,
    reference: "AO-1",
    legal_basis: "Article 3",
    received_at: at,
    territory: "The Union",
    redress: "A court",
  };
  return { order_id: id, seq: 1, staff: id, entered_at: at, order, content };
}

const removed = {
  named: { post_id: post },
  case_id: id,
  effect: "removed",
  decided_at: at,
} as const;
const nobody = { named: { account: id }, case_id: null, effect: "no_case" } as const;
const unclear = {
  named: { post_id: post, comment_id: post },
  case_id: id,
  effect: "not_followed",
  not_followed: "unclear",
  decided_at: at,
} as const;
const forged = { ...unclear, not_followed: "not_an_order" } as const;

test("an order is due an answer once its cases are decided, and none if no authority wrote it", () => {
  const state = (content: OrderView["content"], more: Partial<OrderView> = {}) =>
    answerStateOf({ ...view("content", content), ...more });
  expect(state([removed, nobody])).toBe("due");
  expect(state([nobody])).toBe("due");
  expect(state([removed, { ...removed, effect: "undecided" }])).toBe("undecided");
  expect(state([forged, nobody])).toBe("not_needed");
  expect(state([forged, removed])).toBe("due");
  expect(state([removed], { answered_at: at })).toBe("answered");
  expect(state([removed], { answered_at: at, not_an_order: true })).toBe("not_needed");
  expect(state([removed], { ended: "withdrawn" })).toBe("over");
});

test("the answer about terrorist content fills the form for what was removed and the one for the rest", () => {
  const both = answerIn("en", view("terrorist", [removed, nobody, unclear]));
  const [done = "", rest = ""] = both.split("\n\n\n");
  expect(done).toMatch(/^ANNEX II\n/);
  expect(done).toMatch(new RegExp(`issued the removal order: AO-1\\nFile.*: ${id}\\nTime`));
  expect(done).toMatch(
    new RegExp(`\\n- post ${post}: removed on January 31, 2026 at .* [AP]M \\S`),
  );
  expect(done).not.toContain(id.concat(":"));
  expect(rest).toMatch(/^ANNEX III\n/);
  expect(rest).toContain("[x] force majeure");
  expect(rest).toContain("[ ] the removal order contains manifest errors");
  expect(rest).toContain("[x] the removal order does not contain sufficient information");
  expect(rest).toContain(`- profile of account ${id}: not public here when the order was entered`);
  expect(rest).toContain(`- comment ${post} under post ${post}: not removed, because the order`);
  expect(answerIn("de", view("terrorist", [removed]))).toMatch(/^ANHANG II\n.*Datum: \[Datum\]$/s);
});

test("the answer names the parts of a profile that are gone, never the whole profile", () => {
  const profile = { ...removed, named: { account: id } };
  const text = answerIn(
    "en",
    view("terrorist", [{ ...profile, withheld_fields: ["handle", "bio"] }]),
  );
  expect(text).toContain(`- profile of account ${id}, only these parts: Handle, Bio: removed on`);
});

test("only an answer that says a piece cannot be removed since it was not public asks for a check", () => {
  expect(claimsAbsence(view("terrorist", [removed, nobody]))).toBe(true);
  expect(claimsAbsence(view("terrorist", [removed]))).toBe(false);
  expect(claimsAbsence(view("content", [nobody]))).toBe(false);
});

test("the answer about other content says whether and when we acted, in one list", () => {
  const text = answerIn("de", view("content", [removed, unclear]));
  expect(text).toMatch(
    /^Ihre Anordnung: AO-1\nOffice of the Interior \(DE\)\nEingegangen: 31\. Januar/,
  );
  expect(text).toMatch(new RegExp(`\\n- Beitrag ${post}: entfernt am 31\\. Januar 2026`));
  expect(text).toContain("nicht entfernt, weil die Anordnung nicht genug sagt");
});
