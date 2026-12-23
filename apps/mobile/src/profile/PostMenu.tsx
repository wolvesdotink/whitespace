import { IconButton, PillButton, useTheme } from "@whitespace/ui";
import { type Href, useFocusEffect } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View, type ViewProps } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Problem } from "../session/problems";

type KeyEvent = Parameters<NonNullable<ViewProps["onKeyDown"]>>[0];

type MenuState =
  | { readonly kind: "closed" }
  | { readonly kind: "open" }
  | { readonly kind: "deleting" }
  | { readonly kind: "failed"; readonly problem: Problem };

export type PostMenuProps = {
  /**
   * Deletes the account's own post at the hub. The caller takes it out of its
   * lists once the hub did.
   */
  onDelete?: () => Promise<{ ok: true } | { ok: false; problem: Problem }>;
  /** Where the menu leads, such as to who likes the own post, or to the report of another account's. */
  links?: readonly { readonly href: Href; readonly label: string; readonly name?: string }[];
  /** What the menu belongs to, which its words name: a post, or one of the account's comments. */
  subject?: "post" | "comment";
};

const WORDS = {
  post: { label: "postMenu.label", delete: "postMenu.delete", confirm: "postMenu.confirm" },
  comment: {
    label: "commentMenu.label",
    delete: "commentMenu.delete",
    confirm: "commentMenu.confirm",
  },
} as const;

/**
 * The menu of a post, or of one of the account's own comments. Its first items
 * are the links, if there are any. The last deletes the account's own post,
 * after a question in place of the button, as `Confirm` asks: a deleted
 * post cannot come back, and its id is never published again. The links
 * stand apart above it, so a tap meant for the one does not land on the
 * other, and leave while the deletion is asked, runs or failed.
 *
 * On the web, Escape closes the menu and puts focus on its button, except
 * while the deletion runs: then focus stays on the question, and Escape
 * does nothing. A failed deletion puts focus on "Try again". Following a
 * link closes the menu too, and coming back to the screen puts focus on the
 * button again.
 */
export function PostMenu({ onDelete, links = [], subject = "post" }: PostMenuProps) {
  const intl = useIntl();
  const words = WORDS[subject];
  const linkTo = useLinkTo();
  const theme = useTheme();
  const [state, setState] = useState<MenuState>({ kind: "closed" });
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const open = state.kind !== "closed";
  const button = useRef<FocusTarget>(null);
  const retry = useRef<FocusTarget>(null);
  const followed = useRef(false);
  const close = () => {
    cancel();
    setState({ kind: "closed" });
  };
  useFocusEffect(
    useCallback(() => {
      if (!followed.current) return;
      followed.current = false;
      focus(button.current);
    }, []),
  );
  const onKeyDown = (event: KeyEvent) => {
    if (event.nativeEvent.key !== "Escape" || !open || state.kind === "deleting") return;
    close();
    focus(button.current);
  };
  // A failed deletion takes the question away, and with it the focus: it
  // goes to "Try again", inside the menu, so Escape still closes it.
  const failed = state.kind === "failed";
  useEffect(() => {
    if (failed) refocus(retry.current);
  }, [failed]);

  const remove = async () => {
    if (onDelete === undefined) return;
    setState({ kind: "deleting" });
    const result = await onDelete();
    // On success the post leaves the list, and this menu with it.
    if (!result.ok) setState({ kind: "failed", problem: result.problem });
  };

  let content: React.ReactElement | null = null;
  switch (state.kind) {
    case "closed":
      break;
    case "open":
    case "deleting":
      if (onDelete === undefined) break;
      content = confirming ? (
        <Confirm
          question={intl.formatMessage({ id: words.confirm })}
          confirmLabel={intl.formatMessage({ id: words.delete })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => void remove()}
          onCancel={cancel}
          busy={state.kind === "deleting"}
        />
      ) : (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: words.delete })}
            onPress={ask}
          />
        </View>
      );
      break;
    case "failed":
      content = (
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void remove(),
            ref: retry,
          }}
        />
      );
      break;
  }

  const menu = (
    <>
      <IconButton
        ref={button}
        icon="more"
        label={intl.formatMessage({ id: words.label })}
        expanded={open}
        onPress={() => (open ? close() : setState({ kind: "open" }))}
      />
      {open && (
        <View style={{ width: "100%", gap: theme.space.lg }} testID="post-menu">
          {links.length > 0 && !confirming && state.kind !== "deleting" && (
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {links.map(({ href, ...words }) => {
                const link = linkTo(href);
                return (
                  <PillButton
                    key={words.label}
                    {...link}
                    {...words}
                    onPress={() => {
                      close();
                      followed.current = true;
                      link.onPress();
                    }}
                  />
                );
              })}
            </View>
          )}
          {content !== null && <View style={{ gap: theme.space.sm }}>{content}</View>}
        </View>
      )}
    </>
  );
  // On the web one key handler serves the button and the open menu. The
  // wrapper takes no box of its own, so the two stay where the card puts
  // them.
  return Platform.OS === "web" ? (
    <View style={{ display: "contents" }} onKeyDown={onKeyDown}>
      {menu}
    </View>
  ) : (
    menu
  );
}
