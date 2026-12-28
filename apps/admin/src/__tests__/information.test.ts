import {
  answerIn,
  bodyOf,
  canBeNone,
  type Draft,
  EMPTY_DRAFT,
  type InformationOrderView,
  leftToDo,
  readOrder,
  sameAnswer,
} from "../moderation/information";
import { timeIn } from "../moderation/order";

const id = "0a".repeat(16);
const at = Date.UTC(2026, 0, 31, 14, 5) / 1000;
const given = { account: id, sections: ["identity"], given_at: at };

function view(more: Partial<InformationOrderView> = {}): InformationOrderView {
  const order = {
    authority: "Public prosecutor",
    country: "DE",
    reference: "StA-1",
    legal_basis: "Section 22",
    received_at: at,
    deadline_at: null,
    redress: "A court",
  };
  return { order_id: id, seq: 1, staff: id, entered_at: at, order, given: [], ...more };
}

test("the body holds the order as the hub takes it, or names each field that stops it", () => {
  const draft: Draft = {
    ...EMPTY_DRAFT,
    authority: " Public prosecutor ",
    country: "de",
    reference: "StA-1",
    legalBasis: "Section 22",
    received: "2026-01-31 14:05",
    redress: "A court",
  };
  const received_at = timeIn(draft.received);
  const order = { ...view().order, received_at };
  expect(bodyOf(draft)).toEqual({ order, silent_until: null });
  const silentUntil = "2026-03-01 00:00";
  expect(bodyOf({ ...draft, silentUntil, deadline: draft.received })).toEqual({
    order: { ...order, deadline_at: received_at },
    silent_until: timeIn(silentUntil),
  });
  expect(bodyOf({ ...draft, deadline: "soon", silentUntil: "later" })).toEqual([
    "deadline",
    "silentUntil",
  ]);
  expect(bodyOf(EMPTY_DRAFT)).toHaveLength(6);
});

test("an order asks for its answer, then for telling the person once the silence is over", () => {
  const left = (more: Partial<InformationOrderView>) => leftToDo(view(more), at);
  const answered = { answered_at: at, given: [given] };
  expect(left({ given: [given] })).toBe("answer");
  expect(left(answered)).toBe("tell");
  expect(left({ ...answered, silent_until: at + 1 })).toBe("wait");
  expect(left({ ...answered, silent_until: at })).toBe("tell");
  expect(left({ ...answered, told_at: at })).toBe("done");
  // Nobody is left who could read it.
  expect(left({ ...answered, given: [{ ...given, account: null }] })).toBe("done");
  expect(left({ answered_at: at })).toBe("done");
  expect(left({ answered_at: at, not_an_order: true })).toBe("done");
});

test("the answer promises data only when something was written for the order", () => {
  const nothing = answerIn("en", view());
  expect(nothing).toContain("Your order: StA-1\nPublic prosecutor (DE)\n");
  expect(nothing).toContain("We hold nothing that your order names.");
  expect(answerIn("en", view({ given: [given] }))).toContain("We send you what your order names");
});

test("the answer rests on what the hub says now, on whichever page the order stands", async () => {
  const now = view({ given: [given] });
  const pages = [
    { orders: [view({ order_id: "0b".repeat(16) })], next_cursor: "older" },
    { orders: [now], next_cursor: null },
  ];
  const asked: (string | undefined)[] = [];
  const informationOrders = async (cursor?: string) => {
    asked.push(cursor);
    const data = pages[asked.length - 1];
    if (data === undefined) throw new Error("There is no other page.");
    return { ok: true as const, status: 200 as const, data, headers: new Headers() };
  };
  const read = await readOrder({ informationOrders }, id, new AbortController().signal);
  expect(asked).toEqual([undefined, "older"]);
  expect(read).toEqual(now);
  expect(sameAnswer(view(), now)).toBe(false);
  expect(sameAnswer(now, view({ given: [given, { ...given, account: "0c".repeat(16) }] }))).toBe(
    true,
  );
});

test("another owner can call an order none, also after an answer, until data went out for it", () => {
  const other = "0d".repeat(16);
  expect(canBeNone(view(), id)).toBe(false);
  expect(canBeNone(view(), other)).toBe(true);
  expect(canBeNone(view({ answered_at: at }), other)).toBe(true);
  expect(canBeNone(view({ given: [given] }), other)).toBe(false);
  expect(canBeNone(view({ answered_at: at, not_an_order: true }), other)).toBe(false);
});
