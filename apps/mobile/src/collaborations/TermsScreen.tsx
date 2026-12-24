import type { TermsRead, TermsSide, TermsSignatureState, TermsVersion } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { type Change, ChangeNotice, useChange } from "../members/useChange";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView } from "../page/Timeline";
import { bylineOf, nameOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { projectHref } from "../projects/routes";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf, storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { TermsInput } from "./api";
import { REQUESTS_PATH, reportRequestHref } from "./routes";
import { TermsForm } from "./TermsForm";
import { saysTheSame, TermsText, type Who } from "./TermsText";
import { draftOf, type TermsDraft } from "./termsDraft";

const otherSide = (side: TermsSide): TermsSide => (side === "first" ? "second" : "first");

type Shown = TermsRead & {
  /**
   * The account on the other side: by the terms themselves, or by the list
   * that led here while nobody wrote any. `null` if neither is there.
   */
  readonly other: { readonly account: string; readonly byline: Byline } | null;
  /** The title of the request, if the list that led here has it. */
  readonly title: string;
};

async function readShown(api: AccountApi, request: string): Promise<Outcome<Shown>> {
  const answer = await api.collaborations.readTerms(request);
  if (!answer.ok) return answer;
  const { side, versions } = answer.value;
  const { requestsReceived, requestsSent } = storesFor(api);
  const lists = [requestsReceived, requestsSent].flatMap((list) => list.getSnapshot().items);
  const asked = lists.find(({ id }) => id === request);
  const title = asked?.title ?? "";
  const account =
    versions.find(({ terms }) => terms !== null)?.terms?.accounts[otherSide(side)] ??
    (versions.length === 0 ? asked?.account : null) ??
    null;
  if (account === null) return { ok: true, value: { ...answer.value, title, other: null } };
  const byline = (await bylinesOf(api, [account])).get(account) ?? { kind: "unknown" };
  return { ok: true, value: { ...answer.value, title, other: { account, byline } } };
}

/**
 * The terms of one accepted request: the newest version, what it changes, who
 * signed it and which version holds. The words are the ones a signature
 * covers, and "signed" and "holds" are what this device verified. Below them
 * the person signs the newest version, or writes a new one, in place. Once a
 * moderator removed the request, one sentence says so in the place of both, the
 * same for the two sides, and what both signed stays.
 */
export function TermsScreen({ api, request }: { api: AccountApi; request: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(REQUESTS_PATH);
  // Going back keeps the draft while the page is open. Only "Cancel" drops it.
  const [draft, setDraft] = useState<TermsDraft | null>(null);
  const [opened, setWriting] = useState(false);
  const [answer, again] = useRead(
    useCallback(() => readShown(api, request), [api, request]),
    false,
  );
  // A draft for a request that was removed meanwhile has nowhere to go.
  const isRemoved = answer?.ok === true && answer.value.removed;
  const writing = opened && !isRemoved;
  useUnloadGuard(draft !== null && !isRemoved);
  const top = useRef<FocusTarget>(null);
  const close = () => {
    change.clear();
    setWriting(false);
    focus(top.current);
  };
  const back = writing ? close : leave;
  useSystemBack(back, writing);
  const page = (children: ReactNode) => (
    <ActionScreen
      testID="terms"
      back={back}
      {...(change.failed !== null && { actions: <ChangeNotice change={change} /> })}
    >
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "collaborations.terms.title" })}
        </Text>
      </View>
      {children}
    </ActionScreen>
  );
  const change = useChange(again);
  const last = useRef<Shown>(null);
  if (answer?.ok) last.current = answer.value;
  // Without a line, what the person was about to sign or is writing stays on the page.
  const isKept = change.failed !== null || writing;
  const shown = answer?.ok ? answer.value : isKept ? last.current : null;
  if (shown === null)
    return page(
      answer === null || answer.ok ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.terms.loading" })}
        </Text>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          {...(answer.problem.kind !== "collaboration" && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            },
          })}
        />
      ),
    );
  const { other, versions, project, side, holds, title, removed } = shown;
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const newest = versions[0];
  const write = (input: TermsInput) =>
    void change.run(
      async () => {
        const written = await api.collaborations.writeTerms(request, input);
        if (written.ok) await again();
        return written;
      },
      () => {
        setDraft(null);
        close();
        storesFor(api).announcer.say("collaborations.write.said", { number: input.number });
      },
    );
  if (writing && draft !== null)
    return page(
      <>
        {/* Nobody replaces words they have not seen. */}
        {newest !== undefined && newest.number > draft.base && (
          <Newer {...{ newest, who }} base={versions.find((one) => one.number === draft.base)} />
        )}
        <TermsForm
          {...{ draft, side, change }}
          who={whoOf(shown, intl, "collaborations.write.otherSide")}
          number={(newest?.number ?? 0) + 1}
          held={versions.find(({ number }) => number === holds)?.terms ?? null}
          enter={(entered) => {
            change.clear();
            setDraft(entered);
          }}
          send={write}
          cancel={() => {
            setDraft(null);
            close();
          }}
        />
      </>,
    );
  return page(
    <>
      {other !== null && (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "collaborations.terms.with" })}
          </Text>
          <BylineView
            byline={bylineOf(other.byline, intl, (handle) =>
              linkTo(pageHref(handle, other.account)),
            )}
          />
        </View>
      )}
      {removed && <Text>{intl.formatMessage({ id: "collaborations.removed" })}</Text>}
      {newest === undefined ? (
        !removed && <Text>{intl.formatMessage({ id: "collaborations.terms.none" })}</Text>
      ) : (
        <Versions {...{ api, request, shown, change, who }} read={again} />
      )}
      {/* What this app cannot show, nobody replaces unseen. */}
      {newest?.terms !== null && !removed && (
        <PillButton
          label={intl.formatMessage({
            id: newest === undefined ? "collaborations.write.first" : "collaborations.write.new",
          })}
          onPress={() => {
            change.clear();
            setDraft(draft ?? draftOf(newest?.terms ?? null, title, side));
            setWriting(true);
          }}
          disabled={change.busy}
        />
      )}
      {project !== null && (
        <PillButton
          label={intl.formatMessage({ id: "collaborations.terms.project" })}
          {...linkTo(projectHref(project))}
        />
      )}
      {/* The other side wrote the request itself, or a version that stands here. */}
      {!removed &&
        other !== null &&
        (side === "second" || versions.some(({ writtenBy }) => writtenBy !== side)) && (
          <ReportPageLink
            href={reportRequestHref(request)}
            labels="reportRequest"
            name={title || (newest?.terms?.title ?? "")}
          />
        )}
    </>,
  );
}

/** Names the sides for the reader, the other one with `nobody` if it has no profile. */
function whoOf({ side, other }: Shown, intl: IntlShape, nobody: MessageId): Who {
  return (of) => {
    if (of === side) return null;
    if (other?.byline.kind !== "profile") return intl.formatMessage({ id: nobody });
    // With the handle, which is nobody else's, also if somebody calls themselves "you".
    const values = {
      name: isolate(nameOf(other.byline, intl)),
      handle: isolate(other.byline.profile.handle),
    };
    return intl.formatMessage({ id: "collaborations.terms.person" }, values);
  };
}

/** The version that came while the person wrote, above their form. */
function Newer({
  newest: { number, terms },
  base,
  who,
}: {
  newest: TermsVersion;
  base: TermsVersion | undefined;
  who: Who;
}) {
  const intl = useIntl();
  return (
    <View testID="terms-newer">
      {terms === null ? (
        <Text role="alert">
          {intl.formatMessage({ id: "collaborations.terms.unreadable" }, { number })}
        </Text>
      ) : (
        <>
          <Text>{intl.formatMessage({ id: "collaborations.write.newer" }, { number })}</Text>
          <TermsText {...{ terms, who }} before={base?.terms ?? null} />
        </>
      )}
    </View>
  );
}

/** What signing needs from the page. */
type Signing = {
  readonly api: AccountApi;
  readonly request: string;
  readonly change: Change;
  /** Reads the terms again. */
  readonly read: () => Promise<unknown>;
};

/** The newest version, or the one that holds, with the way to the other of the two. */
function Versions({
  api,
  request,
  shown: { side, versions, holds, project },
  change,
  who,
  read,
}: Signing & { shown: Shown; who: Who }) {
  const intl = useIntl();
  const [showsHolding, setShowsHolding] = useState(false);
  const start = useRef<FocusTarget>(null);
  const holding = versions.find(({ number }) => number === holds);
  const newest = versions[0];
  const version = (showsHolding && holding) || newest;
  if (version === undefined || newest === undefined) return null;
  const { number, writtenBy, writtenAt, note, terms, signatures } = version;
  // What signing would change: against what holds, otherwise against the version before.
  const before =
    version === newest
      ? (holding ?? versions.find((earlier) => earlier.number === number - 1))
      : undefined;
  const writer = who(writtenBy);
  const written = { number, date: dateOf(writtenAt) };
  return (
    <>
      <Panel testID="terms-state">
        <View ref={start} tabIndex={-1}>
          <Text variant="label" level={2}>
            {writer === null
              ? intl.formatMessage({ id: "collaborations.terms.writtenByYou" }, written)
              : intl.formatMessage(
                  { id: "collaborations.terms.writtenBy" },
                  { ...written, who: writer },
                )}
          </Text>
        </View>
        <Signatures {...{ signatures, who, side }} />
        <Holds {...{ version, holds }} />
        {holding !== undefined && holding !== newest && (
          <PillButton
            label={
              showsHolding
                ? intl.formatMessage({ id: "collaborations.terms.showNewest" })
                : intl.formatMessage(
                    { id: "collaborations.terms.showHolding" },
                    { number: holding.number },
                  )
            }
            onPress={() => {
              setShowsHolding(!showsHolding);
              focus(start.current);
            }}
          />
        )}
        {note !== "" && (
          <View>
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "collaborations.terms.note" })}
            </Text>
            <Text>{note}</Text>
          </View>
        )}
      </Panel>
      {terms === null ? (
        <Text role="alert">
          {intl.formatMessage({ id: "collaborations.terms.unreadable" }, { number })}
        </Text>
      ) : (
        <>
          {before !== undefined && (
            <Changes {...{ version, before, writer }} isHolding={before === holding} />
          )}
          <TermsText {...{ terms, who }} before={before?.terms ?? null} />
          {/* Never under the version that holds: it has both signatures. */}
          {signatures[side] === "missing" && (
            <Sign
              key={number}
              {...{ api, request, change, read, side, version, project }}
              who={who(otherSide(side)) ?? ""}
              signed={() => focus(start.current)}
            />
          )}
        </>
      )}
    </>
  );
}

const SIGNED = {
  you: {
    verified: "collaborations.terms.signed.you.verified",
    missing: "collaborations.terms.signed.you.missing",
    failed: "collaborations.terms.signed.you.failed",
    gone: "collaborations.terms.signed.you.failed",
  },
  other: {
    verified: "collaborations.terms.signed.other.verified",
    missing: "collaborations.terms.signed.other.missing",
    failed: "collaborations.terms.signed.other.failed",
    gone: "collaborations.terms.signed.other.gone",
  },
} as const satisfies Record<string, Record<TermsSignatureState, MessageId>>;

function Signatures({
  signatures,
  who,
  side,
}: {
  signatures: TermsVersion["signatures"];
  who: Who;
  side: TermsSide;
}) {
  const intl = useIntl();
  return [side, otherSide(side)].map((of) => {
    const name = who(of);
    const state = signatures[of];
    return (
      <Text key={of}>
        {name === null
          ? intl.formatMessage({ id: SIGNED.you[state] })
          : intl.formatMessage({ id: SIGNED.other[state] }, { who: name })}
      </Text>
    );
  });
}

function Holds({ version, holds }: { version: TermsVersion; holds: number | null }) {
  const intl = useIntl();
  // Of a deleted account only the hub says that it signed, so the app says neither.
  if (Object.values(version.signatures).includes("gone")) return null;
  return (
    <Text>
      {holds === null
        ? intl.formatMessage({ id: "collaborations.terms.holdsNothing" })
        : holds === version.number
          ? intl.formatMessage({ id: "collaborations.terms.holds" })
          : intl.formatMessage({ id: "collaborations.terms.holdsOther" }, { number: holds })}
    </Text>
  );
}

/**
 * The button that signs `version`, below its words, and the question before
 * it. While the other signature cannot be confirmed there is no button: the
 * person would sign because of a yes that nobody gave.
 */
function Sign({
  api,
  request,
  change,
  read,
  side,
  version,
  project,
  who,
  signed,
}: Signing & {
  side: TermsSide;
  version: TermsVersion;
  project: string | null;
  who: string;
  /** Runs once the page shows the signature. */
  signed: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(change.failed);
  const { number } = version;
  const theirs = version.signatures[otherSide(side)];
  if (theirs === "failed" || theirs === "gone")
    return <Text>{intl.formatMessage({ id: "collaborations.sign.unconfirmed" })}</Text>;
  const sign = () =>
    void change.run(
      async () => {
        const answer = await api.collaborations.signTerms(request, side, version);
        if (answer.ok) await read();
        return answer;
      },
      () => {
        close();
        signed();
        storesFor(api).announcer.say("collaborations.sign.said", { number });
      },
    );
  return confirming ? (
    <Confirm
      question={intl.formatMessage(
        { id: `collaborations.sign.${theirs === "verified" ? "holds" : "waits"}` },
        { number, who, project: project === null ? "none" : "made" },
      )}
      confirmLabel={intl.formatMessage({ id: "collaborations.sign.sign" })}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={sign}
      onCancel={cancel}
      busy={change.busy}
      inScroll
    />
  ) : (
    <PillButton
      ref={trigger}
      label={intl.formatMessage({ id: "collaborations.sign.signVersion" }, { number })}
      onPress={ask}
      disabled={change.busy}
    />
  );
}

/** What the marks in the words of `version` compare it with. */
function Changes({
  version,
  before,
  writer,
  isHolding,
}: {
  version: TermsVersion;
  before: TermsVersion;
  /** Who wrote `version`, `null` for the reader. */
  writer: string | null;
  isHolding: boolean;
}) {
  const intl = useIntl();
  const { number } = before;
  const id =
    version.terms === null || before.terms === null
      ? "collaborations.terms.notCompared"
      : saysTheSame(version.terms, before.terms, intl)
        ? "collaborations.terms.same"
        : isHolding
          ? "collaborations.terms.changedHolding"
          : "collaborations.terms.changed";
  return (
    <View testID="terms-changes">
      <Text>{intl.formatMessage({ id }, { number })}</Text>
      {/* A large change and then a small one: only the small one is marked. */}
      {!isHolding && writer !== null && before.writtenBy === version.writtenBy && (
        <Text>
          {intl.formatMessage({ id: "collaborations.terms.sameWriter" }, { number, who: writer })}
        </Text>
      )}
    </View>
  );
}
