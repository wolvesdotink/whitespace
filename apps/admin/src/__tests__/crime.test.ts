import { bodyOf, type Draft, inDanger, withNote } from "../moderation/crime";
import { timeIn } from "../moderation/order";

const draft: Draft = {
  authority: " Police of Example ",
  reference: "",
  reported: "2026-01-31 14:05",
  sent: "The link.",
};

test("a note holds what the police were told, with or without their number", () => {
  const body = {
    authority: "Police of Example",
    reference: null,
    reported_at: timeIn(draft.reported),
    sent: "The link.",
  };
  expect(bodyOf(draft)).toEqual(body);
  expect(bodyOf({ ...draft, reference: " Vg-17 " })).toEqual({ ...body, reference: "Vg-17" });
  expect(bodyOf({ authority: " ", reference: "", reported: "today", sent: "" })).toEqual([
    "authority",
    "reported",
    "sent",
  ]);
});

test("a note that somebody made before shows once", () => {
  const report = { authority: "Police of Example", reported_at: 1, sent: "The link." };
  const first = { staff: "a", noted_at: 2, report: { ...report, reference: null } };
  const numbered = { staff: "b", noted_at: 3, report: { ...report, reference: "Vg-17" } };
  expect(withNote([first], numbered)).toEqual([first, numbered]);
  expect(withNote([first, numbered], first)).toEqual([numbered, first]);
});

test("what to do in danger stands open where a life can depend on it", () => {
  const opened = (category: string, known_images?: readonly unknown[]) =>
    inDanger({ reports: [{ category }], ...(known_images && { known_images }) });
  expect(["violence_or_threat", "self_harm", "child_sexual_abuse"].map((c) => opened(c))).toEqual([
    true,
    true,
    true,
  ]);
  expect(opened("spam")).toBe(false);
  expect(opened("spam", [{}])).toBe(true);
});
