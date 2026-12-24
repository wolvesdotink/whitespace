import {
  type ComponentRef,
  type SetStateAction,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import { type TextInput, View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Outcome } from "../session/controller";
import {
  mayHaveArrived,
  messageOf,
  type OrganisationRefusal,
  type Problem,
  pageRefusal,
} from "../session/problems";

type Failed = {
  readonly problem: Problem;
  /**
   * Sends the same again, after an answer that was lost. A later failure
   * keeps it, such as too many requests, until the hub refuses the change
   * itself: before that the first one may have gone through.
   */
  readonly again: (() => void) | null;
};

/**
 * The refusals about a field of a form, which show under it. The projects
 * module has none that the organisations module lacks.
 */
export const NAME_REFUSALS: readonly OrganisationRefusal[] = [
  "name_too_short",
  "name_too_long",
  "name_bad_characters",
  "name_check_mark",
];
export const DESCRIPTION_REFUSALS: readonly OrganisationRefusal[] = [
  "description_too_long",
  "description_bad_characters",
  "too_many_line_breaks",
];
export const LINKS_REFUSALS: readonly OrganisationRefusal[] = ["invalid_links"];
export const HANDLE_REFUSALS: readonly OrganisationRefusal[] = [
  "unknown_handle",
  "cannot_invite_account",
  "already_a_member",
];
const FIELD_REFUSALS: readonly OrganisationRefusal[] = [
  ...NAME_REFUSALS,
  ...DESCRIPTION_REFUSALS,
  ...LINKS_REFUSALS,
  ...HANDLE_REFUSALS,
  "invalid_legal_entity",
  "invalid_legal_address",
  "invalid_legal_contact",
  "invalid_website",
];

const concerns = (failed: Failed | null, codes: readonly OrganisationRefusal[]) => {
  const code = failed === null ? null : pageRefusal(failed.problem);
  return codes.some((known) => known === code);
};

/** Whether the hub refused the change itself, and not only the request, such as for too many of them. */
const refusesChange = (problem: Problem) =>
  pageRefusal(problem) !== null || problem.kind === "not_placed";

export type Change = ReturnType<typeof useChange>;

/**
 * The changes a screen sends, one at a time, and why the last one failed.
 * After a failure the hub knows something the screen does not: a role lost
 * meanwhile, or a change whose answer was lost. So `read` reads the screen
 * again. The app repeats nothing by itself; after a lost answer the person
 * can send the same again, which the hub answers as the first time. A form
 * keeps what the person enters in `useEntered`, since "the same" is what it
 * held when it was sent. `run` answers whether the change went through.
 */
export function useChange(read: () => void) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<Failed | null>(null);
  // A second press can arrive before the button shows as disabled.
  const running = useRef(false);
  const run = useCallback(
    async <T,>(
      send: () => Promise<Outcome<T>>,
      done: (value: T) => void,
      unsure = false,
    ): Promise<boolean> => {
      if (running.current) return false;
      running.current = true;
      setBusy(true);
      const answer = await send();
      running.current = false;
      setBusy(false);
      if (answer.ok) {
        setFailed(null);
        done(answer.value);
        return true;
      }
      const { problem } = answer;
      const refused = problem.kind === "collaboration" || refusesChange(problem);
      const lost = mayHaveArrived(problem) || (unsure && !refused);
      setFailed({ problem, again: lost ? () => void run(send, done, true) : null });
      read();
      return false;
    },
    [read],
  );
  /** Forgets why the last change failed, as when the form it came from closes. */
  const clear = useCallback(() => setFailed(null), []);
  return { busy, failed, run, clear };
}

/**
 * What a person enters in a form that `change` sends. Entering something
 * else forgets why the last change failed, and with it "Try again", which
 * would send what the form does not show any more.
 */
export function useEntered<T>({ clear }: Change, initial: T) {
  const [entered, setEntered] = useState(initial);
  const enter = useCallback(
    (next: SetStateAction<T>) => {
      clear();
      setEntered(next);
    },
    [clear],
  );
  return [entered, enter] as const;
}

/**
 * Why the last change failed, for the screen's action bar: there it shows
 * wherever the person scrolled, and stays when the row they acted on
 * leaves. It takes focus. A refusal about a field shows under the field.
 */
export function ChangeNotice({ change: { failed, busy } }: { change: Change }) {
  const intl = useIntl();
  const notice = useRef<FocusTarget>(null);
  const shown = concerns(failed, FIELD_REFUSALS) ? null : failed;
  useEffect(() => {
    if (shown !== null) focus(notice.current);
  }, [shown]);
  if (shown === null) return null;
  return (
    <View ref={notice} tabIndex={-1} testID="change-failed">
      <ProblemNotice
        problem={shown.problem}
        {...(shown.again !== null && {
          action: {
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: shown.again,
            disabled: busy,
          },
        })}
      />
    </View>
  );
}

/** The props of the field that `codes` concern: its ref, and the sentence once one refused it. */
export function useRefusedField({ failed }: Change, codes: readonly OrganisationRefusal[]) {
  const intl = useIntl();
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const refused = concerns(failed, codes) ? failed : null;
  useEffect(() => {
    if (refused !== null) focus(field.current);
  }, [refused]);
  return {
    ref: field,
    ...(refused !== null && { error: intl.formatMessage(messageOf(refused.problem)) }),
  };
}
