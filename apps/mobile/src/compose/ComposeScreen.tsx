import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useFocusEffect, useRouter } from "expo-router";
import { useCallback, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { deviceLanguages, languageName, roomOf } from "./rules";

/**
 * Writes a text post. The draft lives in the account's `DraftStore`, so
 * leaving the tab keeps it. The post button sits at the bottom, above the
 * tab bar. After the hub took the post, the profile tab opens, where it is
 * the newest post, if the person is still here; if they went elsewhere
 * meanwhile, they stay there, and the app says that the post is published.
 * After a lost answer, "Edit the post" first asks the hub for the post.
 */
export function ComposeScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const locales = useLocales();
  const { draft } = storesFor(api);
  const state = useSnapshot(draft);
  const [choosing, setChoosing] = useState(false);
  // Whether this tab is the one on screen. A send can end after the person
  // left it, and then must not take them anywhere.
  const here = useRef(false);
  useFocusEffect(
    useCallback(() => {
      here.current = true;
      return () => {
        here.current = false;
      };
    }, []),
  );

  const offered = useMemo(
    () => deviceLanguages(locales.map((locale) => locale.languageTag)),
    [locales],
  );
  // Until the person chooses, the post carries the device's first language.
  const language = state.language === undefined ? (offered[0] ?? null) : state.language;
  const room = roomOf(state.text);
  const { sending } = state;
  const locked = sending.kind !== "idle" && sending.kind !== "published";

  const send = async () => {
    const sent = await draft.send(language);
    if (sent && here.current) router.navigate("/profile");
  };

  // A refusal of the text belongs to the field; anything else to the screen.
  const problem: Problem | null =
    sending.kind === "idle" || sending.kind === "unknown" ? sending.problem : null;
  const fieldProblem = problem?.kind === "post_text" ? problem : null;
  const screenProblem = problem !== null && problem.kind !== "post_text" ? problem : null;
  const fieldError =
    fieldProblem !== null
      ? intl.formatMessage(messageOf(fieldProblem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "compose.over" }, { over: room.over })
        : undefined;
  const hint =
    room.kind === "left"
      ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
      : undefined;

  const languageLabel =
    language === null
      ? intl.formatMessage({ id: "compose.languageNone" })
      : languageName(language, intl.locale);

  return (
    <ActionScreen
      testID="compose"
      endSpace={tabBar}
      scroll={scroll}
      actions={
        sending.kind === "unknown" ? (
          <>
            <PillButton
              label={intl.formatMessage({ id: "compose.edit" })}
              onPress={() => void draft.edit()}
            />
            <PillButton
              variant="primary"
              label={intl.formatMessage({ id: "compose.sendAgain" })}
              onPress={() => void send()}
            />
          </>
        ) : (
          <PillButton
            variant="primary"
            label={intl.formatMessage({
              id:
                sending.kind === "checking"
                  ? "compose.checking"
                  : locked
                    ? "compose.posting"
                    : "compose.post",
            })}
            disabled={locked || room.kind === "empty" || room.kind === "over"}
            onPress={() => void send()}
          />
        )
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "compose.title" })}
        </Text>
        <TextField
          testID="compose-text"
          label={intl.formatMessage({ id: "compose.label" })}
          value={state.text}
          onChangeText={(text) => draft.setText(text)}
          multiline
          disabled={locked}
          {...(hint !== undefined && { hint })}
          {...(fieldError !== undefined && { error: fieldError })}
        />
        <View style={{ gap: theme.space.sm }}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              flexWrap: "wrap",
              gap: theme.space.sm,
            }}
          >
            <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
              <Text tone="muted">
                {intl.formatMessage({ id: "compose.language" }, { language: languageLabel })}
              </Text>
            </View>
            {!locked && (
              <PillButton
                label={intl.formatMessage({ id: "compose.changeLanguage" })}
                expanded={choosing}
                onPress={() => setChoosing((open) => !open)}
              />
            )}
          </View>
          {choosing && !locked && (
            <View
              testID="compose-languages"
              style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
            >
              {[...offered, null].map((choice) => (
                <PillButton
                  key={choice ?? "none"}
                  label={
                    choice === null
                      ? intl.formatMessage({ id: "compose.languageNone" })
                      : languageName(choice, intl.locale)
                  }
                  onPress={() => {
                    draft.setLanguage(choice);
                    setChoosing(false);
                  }}
                />
              ))}
            </View>
          )}
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "compose.languageWhy" })}
          </Text>
        </View>
        {sending.kind === "published" && (
          <Text aria-live="polite">{intl.formatMessage({ id: "compose.published" })}</Text>
        )}
        {(sending.kind === "unknown" || sending.kind === "checking") && (
          <Text role="alert">{intl.formatMessage({ id: "compose.unknown" })}</Text>
        )}
        {screenProblem !== null && <ProblemNotice problem={screenProblem} />}
      </Panel>
    </ActionScreen>
  );
}
