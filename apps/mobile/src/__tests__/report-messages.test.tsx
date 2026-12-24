// The form that reports messages: which ones it offers, and what it sends.

import type { MessageLine } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { ReportMessagesScreen } from "../messages/ReportMessagesScreen";
import type { AccountApi, NewReport } from "../session/controller";
import { memoryApi, OWN, profileOf } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ADA = "b".repeat(32);
const BEN = "c".repeat(32);
const CHOIR = "3".repeat(64);
const [OLD, NEW] = ["1".repeat(64), "2".repeat(64)];
const PROOF = { device: "d", epoch: 1, tag: "t", opening_key: "k", plaintext: null };
const PHOTO = { content_id: "c", key: "k", size: 1, media_type: "image/jpeg", locations: ["p"] };
type Message = Extract<MessageLine, { kind: "message" }>;

const message = (text: string | null, more: Partial<Message> = {}): Message => ({
  ...{ kind: "message", id: null, account: ADA, at: 1_800_000_000, text, replyTo: null },
  ...{ evidence: PROOF, state: "received", ...more },
});

/** Opens the form over a conversation that is over and one that is open, or a group, and gives what it sends. */
async function open(
  lines: Record<string, Message[]>,
  answer?: () => ReturnType<AccountApi["reportPost"]>,
  readable = true,
) {
  const profiles = new Map([
    [ADA, profileOf(ADA, "ada", "Ada")],
    [BEN, profileOf(BEN, "ben", "Ben")],
  ]);
  const memory = memoryApi({ profiles });
  const group = CHOIR in lines;
  const whose = group
    ? { with: null, group: { founder: BEN, name: null, full: false } }
    : { with: ADA, group: null };
  const conversations = Object.entries(lines).map(([id, all]) => ({
    ...({ id, ...whose, state: id === OLD ? "left" : "open", lines: all.length } as const),
    ...{ at: 1_800_000_000, unread: false },
  }));
  const messages: Awaited<ReturnType<AccountApi["openMessages"]>> = {
    ...noMessages,
    conversations,
    lines: async (id, from, to) => (lines[id] ?? []).slice(from - 1, to),
    reported: (chosen) => {
      if (!readable) throw new Error("the store does not open");
      return chosen.map((line) => ({
        ...{ ...PROOF, received_at: line.at },
        plaintext: (line.kind === "message" && (line.evidence?.plaintext ?? line.text)) || "",
      }));
    },
  };
  const sent: NewReport[] = [];
  const api: AccountApi = {
    ...memory.api,
    openMessages: async () => messages,
    reportPost: (report) => {
      sent.push(report);
      return answer?.() ?? memory.api.reportPost(report);
    },
  };
  const [place, other] = group ? [CHOIR, null] : [ADA, ADA];
  await renderScreens(api, {
    index: () => <ReportMessagesScreen api={api} place={place} other={other} />,
  });
  const boxes = await screen.findAllByTestId("report-message");
  return { sent, boxes };
}

const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));

/** Fills in the rest of a report without a name, and sends it. */
async function send() {
  await press(en["report.category.child_sexual_abuse"]);
  await press(en["report.ground.illegal"]);
  await fireEvent.changeText(screen.getByTestId("report-explanation"), "They follow me.");
  await fireEvent.press(screen.getByTestId("report-good-faith"));
  await press(en["report.send"]);
}

it("sends the chosen messages of one conversation in their order, whole, and nothing else", async () => {
  const long = "a".repeat(3_000);
  const { sent, boxes } = await open({
    [OLD]: [message("Before.")],
    [NEW]: [
      message("Mine.", { account: OWN, evidence: null, state: "sent" }),
      message(long),
      message(null),
      message("No proof.", { evidence: null }),
      message("", { photo: PHOTO, evidence: { ...PROOF, plaintext: "the photo" } }),
      message("Your door.", { photo: PHOTO }),
      message("Look outside."),
    ],
  });
  expect(boxes).toHaveLength(5);
  expect(screen.queryByText(/Mine|No proof/)).toBeNull();
  expect(screen.getByText(/^Some messages from .+ are missing here/)).toBeOnTheScreen();
  expect(screen.getByText(en["report.messagesWhat"])).toBeOnTheScreen();
  expect(
    screen.getByText(/^Whitespace does not tell .+ that you reported\. But /),
  ).toBeOnTheScreen();
  expect(screen.getByTestId("report-missing")).toHaveTextContent(en["report.missing.messages"]);
  expect(screen.getByRole("checkbox", { name: /: Photo: .?Your door\..?$/ })).toBeOnTheScreen();
  const [before, first, photo, , last] = boxes;
  if (!before || !first || !photo || !last) throw new Error("five messages");
  expect(photo).toHaveAccessibleName(/: An image without a description\.$/);

  await fireEvent.press(last);
  await fireEvent.press(photo);
  await fireEvent.press(first);
  expect(before).toBeDisabled();
  expect(screen.getByText(/^A report is about one conversation/)).toBeOnTheScreen();
  await press(en["report.category.harassment"]);
  await press(en["report.ground.guideline"]);
  await fireEvent.changeText(screen.getByTestId("report-explanation"), "They follow me.");
  await press(en["report.send"]);
  expect(await screen.findByTestId("report-result")).toBeOnTheScreen();
  const proof = { ...PROOF, received_at: 1_800_000_000 };
  expect(sent).toEqual([
    {
      ...{ account: ADA, group_id: NEW, category: "harassment", ground: "guideline" },
      explanation: "They follow me.",
      messages: [
        { ...proof, plaintext: long },
        { ...proof, plaintext: "the photo" },
        { ...proof, plaintext: "Look outside." },
      ],
    },
  ]);
  expect(await screen.findByRole("button", { name: en["block.block"] })).toBeOnTheScreen();
});

it("takes the messages of one person in a group, and names them where the person chooses and blocks", async () => {
  const { sent, boxes } = await open({
    [CHOIR]: [
      message("Mine.", { account: OWN, evidence: null, state: "sent" }),
      message("I know your door."),
      message("I bring cake.", { account: BEN }),
      message("Look outside."),
    ],
  });
  expect(screen.getByText(en["report.groupGuess"])).toBeOnTheScreen();
  const [first, bens, last] = boxes;
  if (!first || !bens || !last) throw new Error("three messages");
  expect(first).toHaveAccessibleName(/^.?Ada.?, .+: .?I know your door\..?$/);
  expect(bens).toHaveAccessibleName(/^.?Ben.?, .+: .?I bring cake\..?$/);
  await fireEvent.press(bens);
  expect(first).toBeDisabled();
  await fireEvent.press(bens);
  await fireEvent.press(first);
  expect(bens).toBeDisabled();
  expect(last).toBeEnabled();
  expect(screen.getByTestId("report-messages-why")).toHaveTextContent(en["report.groupOther"]);
  await send();
  expect(await screen.findByText(/no longer see what .?Ada.? writes in this group/)).toBeVisible();
  expect(sent).toMatchObject([
    { account: ADA, group_id: CHOIR, messages: [{ plaintext: "I know your door." }] },
  ]);
});

it("takes 20 messages, and another only in place of one", async () => {
  const own = message("Mine.", { account: OWN, evidence: null, state: "sent" });
  const theirs = Array.from({ length: 21 }, (_, n) => message(`${n}`));
  const { boxes } = await open({ [NEW]: [own, ...theirs] });
  expect(screen.queryByText(/are missing here/)).toBeNull();
  const why = screen.getByTestId("report-messages-why");
  for (const box of boxes.slice(0, 20)) await fireEvent.press(box);
  expect(boxes[20]).toBeDisabled();
  expect(why).toHaveTextContent(/^One report takes no more than 20 messages/);
  expect(why).toHaveProp("aria-live", "polite");
  const [first] = boxes;
  if (!first) throw new Error("a message");
  await fireEvent.press(first);
  expect(boxes[20]).toBeEnabled();
});

it("takes input again when the device cannot read the messages", async () => {
  const { sent, boxes } = await open({ [NEW]: [message("Look outside.")] }, undefined, false);
  for (const box of boxes) await fireEvent.press(box);
  await send();
  expect(await screen.findByTestId("report-problem")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["report.send"] })).toBeEnabled();
  expect(sent).toEqual([]);
});

it("asks for the statement of good faith again once other messages are chosen, also after a lost answer", async () => {
  const lost = async () => ({ ok: false, problem: { kind: "unreachable" } }) as const;
  const { boxes } = await open({ [NEW]: [message("One."), message("Two.")] }, lost);
  const [first, second] = boxes;
  if (!first || !second) throw new Error("two messages");
  await fireEvent.press(first);
  await send();
  expect(await screen.findByText(en["report.messagesLost"])).toBeOnTheScreen();
  expect(screen.getByTestId("report-good-faith")).toBeChecked();
  await fireEvent.press(second);
  expect(screen.getByTestId("report-good-faith")).not.toBeChecked();
});
