// The comments screen over the account API in memory, with a post of
// another account and one of the own, and the steps its tests share.

import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { Text } from "react-native";
import { CommentsScreen } from "../comments/CommentsScreen";
import { HiddenCommentsScreen } from "../comments/HiddenCommentsScreen";
import type { OwnComment, PostComment } from "../session/controller";
import { LONG_NAME, RTL_NAME } from "./fixtures";
import { memoryApi, OWN, profileOf, textPost } from "./memoryApi";
import { renderScreens } from "./screens";

const en = MESSAGES.en;
export const B = "b".repeat(32);
export const C = "c".repeat(32);
export const D = "d".repeat(32);
/** A post of B's, with an id of the form the hub writes. */
export const P = `01${"0".repeat(63)}1`;
/** What the screen behind the comments shows. */
export const HOME = "home screen";
/** The own account's post, which has no comments. */
export const OWN_POST = `01${"0".repeat(63)}2`;

export function comment(id: string, writer: string, text: string): PostComment {
  return { id, writer, text, language: "en", cameBackAt: null, receivedAt: 1_800_000_000 };
}

export function world() {
  return {
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [B, profileOf(B, "aurelia", LONG_NAME)],
      [C, profileOf(C, "noa", RTL_NAME)],
    ]),
    posts: new Map([
      [B, [textPost(P, B, "Morning light on the harbour.", 1_800_000_300)]],
      [OWN, [textPost(OWN_POST, OWN, "My own post.", 1_800_000_100)]],
    ]),
    following: [B],
    comments: new Map([
      [
        P,
        [
          comment("k1", C, "The light is lovely."),
          comment("k2", B, `A word without end: ${"a".repeat(300)}`),
          comment("k3", D, "No profile here."),
        ],
      ],
    ]),
  };
}

type Memory = ReturnType<typeof memoryApi>;

export async function renderComments(memory: Memory, post = P, author?: string) {
  await renderScreens(
    memory.api,
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => <Text>{HOME}</Text>,
      "post-comments/[post]": () => (
        <CommentsScreen api={memory.api} post={post} {...(author !== undefined && { author })} />
      ),
      "topic/[topic]": () => null,
      "place/[area]": () => null,
      "hidden-comments/[post]": () => <HiddenCommentsScreen api={memory.api} post={post} />,
    },
    `/post-comments/${post}`,
  );
}

/** An own comment that is not published. */
export function own(
  id: string,
  state: OwnComment["state"],
  reason: OwnComment["reason"] = null,
  appeal: OwnComment["appeal"] = null,
): OwnComment {
  return { id, text: `Words of ${id}.`, state, reason, appeal };
}

/** The comments screen of B's post once it shows `comments` of the own account. */
export async function renderOwn(...comments: OwnComment[]): Promise<Memory> {
  const memory = memoryApi({ ...world(), ownComments: new Map([[P, comments]]) });
  await renderComments(memory);
  await screen.findByText(comments[0]?.text ?? "");
  return memory;
}

export async function press(name: string) {
  await fireEvent.press(screen.getByRole("button", { name }));
}

/** Answers the open question with its button `name`. */
export async function confirm(name: string) {
  await fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name }));
}

/** Deletes the first own comment on the screen, and answers the question. */
export async function deleteFirst() {
  const menu = screen.getAllByRole("button", { name: en["commentMenu.label"] })[0];
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await press(en["commentMenu.delete"]);
  await confirm(en["commentMenu.delete"]);
}

export async function write(text: string) {
  await fireEvent.changeText(await screen.findByLabelText(en["comments.label"]), text);
}
