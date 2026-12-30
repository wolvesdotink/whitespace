import type { MessageId } from "@whitespace/i18n";
import { Icon, List, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useId, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Keyboard, Platform, type TextInput, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
import { LockNote } from "../passkeys/LockNote";
import { useOneAtATime, useQuestion } from "../passkeys/useQuestion";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import type { ScreenLock } from "../session/screenLock";
import { Confirm, useConfirmation } from "./Confirm";
import { PhraseField } from "./PhraseField";
import { useHiddenInSwitcher } from "./switcher";

/**
 * The place of the first word of `typed` that is not the one of `words`,
 * from 1, or `null` if it is the whole phrase. One word too many is wrong
 * at its own place.
 */
function wrongWord(words: readonly string[], typed: string): number | null {
  const given = typed.trim().toLowerCase().split(/\s+/);
  for (let i = 0; i < Math.max(words.length, given.length); i++) {
    if (given[i] !== words[i]) return i + 1;
  }
  return null;
}

const CREATION = {
  title: "recovery.title",
  body: "recovery.body",
  pointOnce: "recovery.pointOnce",
  checkBody: "recovery.checkBody",
  finish: "recovery.finish",
  confirmLater: "recovery.confirmLater",
  confirmGoOn: "recovery.confirmGoOn",
} as const satisfies Record<string, MessageId>;

const REPLACING = {
  title: "replace.newTitle",
  body: "replace.newBody",
  pointOnce: "replace.pointOnce",
  checkBody: "replace.checkBody",
  finish: "replace.finish",
  confirmLater: "replace.confirmStop",
  confirmGoOn: "replace.stop",
} as const satisfies Record<keyof typeof CREATION, MessageId>;

/**
 * Shows the recovery phrase on a press, and deletes this device's copy once
 * the person typed all of it back from their note. A mistake in a word
 * nobody checked would lose the account, so the check asks for every word.
 * The words leave this component's memory when it closes. With `replaces`
 * they are new ones, and this device keeps no copy. The phone's own way back
 * goes from the check to the words, and from the words does what "Not now" does.
 */
export function KeepPhrase({
  replaces = false,
  finish,
  lock,
  read,
  storageKept,
  onKept,
  onLater,
  askLater,
}: {
  replaces?: boolean;
  /** What the last button says, where the words do not count yet after it. */
  finish?: MessageId;
  /** What asks who holds the phone before `read` gives the words of this device. */
  lock?: ScreenLock | undefined;
  read: () => Promise<Outcome<readonly string[]>>;
  /** Whether the browser agreed to keep the site's data, `null` while it has not said. Left out where the screen does not know. */
  storageKept?: boolean | null;
  /** Deletes this device's copy. Resolves what went wrong, or `null` once it is gone. */
  onKept: () => Promise<Problem | null>;
  onLater: () => void;
  /** Whether "Not now" first says what the person risks. */
  askLater: boolean;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const [words, setWords] = useState<readonly string[] | null>(null);
  const [shown, setShown] = useState(false);
  const [checking, setChecking] = useState(false);
  const [typed, setTyped] = useState("");
  const [wrong, setWrong] = useState<{ readonly at: number; readonly time: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const showFirst = useId();
  const heading = useRef<FocusTarget>(null);
  const field = useRef<ComponentRef<typeof TextInput>>(null);

  const locked = useQuestion(lock?.question);
  const once = useOneAtATime();
  const text = replaces ? REPLACING : CREATION;
  const turned = useRef(replaces);
  const running = useRef(false);

  // The button that was pressed is gone in the other half of the screen:
  // focus goes to the new heading once it shows.
  useEffect(() => {
    if (turned.current) focus(heading.current);
    turned.current = false;
  });
  useEffect(() => {
    if (wrong === null) return;
    // On a phone the keyboard would hide the sentence under the field.
    if (Platform.OS === "web") field.current?.focus();
    else Keyboard.dismiss();
  }, [wrong]);
  const go = (check: boolean) => {
    turned.current = true;
    setChecking(check);
    setShown(!check);
    setProblem(null);
    setWrong(null);
  };
  const show = async () => {
    setProblem(null);
    if (words === null) {
      const phrase = await locked.ask(read);
      if (!phrase.ok) {
        setProblem(phrase.problem);
        return;
      }
      setWords(phrase.value);
    }
    setShown(!shown);
  };
  const check = async () => {
    if (words === null || running.current) return;
    const at = wrongWord(words, typed);
    setWrong((last) => (at === null ? null : { at, time: (last?.time ?? 0) + 1 }));
    if (at !== null) return;
    running.current = true;
    setBusy(true);
    setProblem(await onKept());
    setBusy(false);
    running.current = false;
  };

  const later = askLater ? ask : onLater;
  const leave = useSystemBack(() => {
    if (busy) return;
    if (confirming) cancel();
    else if (checking) go(false);
    else later();
  }, checking || askLater);

  return (
    <ActionScreen
      testID="recovery"
      actions={
        confirming ? (
          <Confirm
            question={say(text.confirmLater)}
            confirmLabel={say(text.confirmGoOn)}
            cancelLabel={say("common.cancel")}
            onConfirm={() => leave(onLater)}
            onCancel={cancel}
          />
        ) : checking ? (
          <>
            <PillButton label={say("recovery.again")} onPress={() => go(false)} disabled={busy} />
            <PillButton
              variant="primary"
              label={say(busy && replaces ? "replace.sending" : (finish ?? text.finish))}
              onPress={() => void check()}
              disabled={busy || typed.trim() === ""}
            />
          </>
        ) : (
          <>
            <PillButton ref={trigger} label={say("recovery.later")} onPress={later} />
            {words === null && (
              <Text variant="caption" tone="muted" nativeID={showFirst}>
                {intl.formatMessage({ id: "recovery.showFirst" }, { button: say("recovery.show") })}
              </Text>
            )}
            <PillButton
              variant="primary"
              label={say("recovery.written")}
              onPress={() => go(true)}
              disabled={words === null}
              {...(words === null && { describedBy: showFirst })}
            />
          </>
        )
      }
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <View ref={heading} tabIndex={-1}>
          <Text variant="headline" level={1}>
            {say(checking ? "recovery.checkTitle" : text.title)}
          </Text>
        </View>
        {checking ? (
          <>
            <Text>{say(text.checkBody)}</Text>
            <PhraseField
              ref={field}
              value={typed}
              onChangeText={setTyped}
              {...(wrong !== null && {
                error: intl.formatMessage({ id: "recovery.checkWrong" }, { number: wrong.at }),
                errorKey: wrong.time,
              })}
              disabled={busy}
            />
          </>
        ) : (
          <>
            <Text>{say(text.body)}</Text>
            {/* The words take the place of the points, or they would open below the fold. */}
            {!shown && (
              <>
                <List
                  items={[
                    say("recovery.pointWhoever"),
                    say("recovery.pointNobody"),
                    say("recovery.pointPaper"),
                    say(text.pointOnce),
                    ...(Platform.OS === "web" && !replaces ? [say("recovery.pointEvict")] : []),
                  ]}
                />
                {Platform.OS === "web" && (storageKept === false || storageKept === null) && (
                  <Text testID="recovery-not-kept">{say("recovery.notKept")}</Text>
                )}
              </>
            )}
            <PillButton
              label={say(shown ? "recovery.hide" : "recovery.show")}
              expanded={shown}
              onPress={() => void once(show)}
            />
            {words === null && <LockNote lock={lock} />}
            {shown && words !== null && <Words words={words} />}
          </>
        )}
        {problem !== null && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}

/** The numbered words. Nothing announces them: a screen reader reads them where the person goes. */
function Words({ words }: { words: readonly string[] }) {
  const theme = useTheme();
  const intl = useIntl();
  const list = useRef<FocusTarget>(null);
  useHiddenInSwitcher();
  // The words are English in every language of the app, and a browser that
  // translates the page would change them and send them to its service.
  // React Native Web passes neither attribute on.
  useEffect(() => {
    const element = webElement(list.current);
    element?.setAttribute("lang", "en");
    element?.setAttribute("translate", "no");
  }, []);
  return (
    <View
      ref={list}
      testID="recovery-words"
      role="list"
      style={{ flexDirection: "row", flexWrap: "wrap", rowGap: theme.space.sm }}
    >
      {words.map((word, i) => (
        <View
          // biome-ignore lint/suspicious/noArrayIndexKey: a word can be there twice; its place names it.
          key={i}
          role="listitem"
          style={{ width: "50%", flexDirection: "row", gap: theme.space.sm }}
        >
          <Text tone="muted">{intl.formatNumber(i + 1)}</Text>
          <Text>{word}</Text>
        </View>
      ))}
    </View>
  );
}
