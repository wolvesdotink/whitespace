import type { TermsRead, TermsSide, TermsSignatureState, TermsVersion } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { Fragment, type ReactNode, useCallback, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
import { useFormGuard, useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { type Change, ChangeNotice, useChange } from "../members/useChange";
import { MESSAGES_OFFERED } from "../messages/offered";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView } from "../page/Timeline";
import { nameOf, personByline } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import { projectHref } from "../projects/routes";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf, type Person, storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { ActsFor, SignerCameBack } from "./ActsFor";
import type { TermsInput } from "./api";
import { PayerSetUp } from "./PayerSetUp";
import { unprovenOf } from "./parts";
import { sidesOf } from "./requests";
import { partsPath, reportRequestHref, requestsPath, threadHref } from "./routes";
import { TermsForm } from "./TermsForm";
import { saysTheSame, TermsText, type Who } from "./TermsText";
import { draftOf, type TermsDraft } from "./termsDraft";

const SIDES: readonly TermsSide[] = ["first", "second"];
const otherSide = (side: TermsSide): TermsSide => (side === "first" ? "second" : "first");

export type Shown = TermsRead & {
  /**
   * The other side: by the terms themselves, or by the list that led here
   * while nobody wrote any. `null` if neither is there.
   */
  readonly other: Person | null;
  /** The name of the organisation for which the account acts, if it does. */
  readonly own: string | null;
  /** Whether the account is an owner of it. Nobody else pays for an organisation. */
  readonly isOwner: boolean;
  /** What names whoever signed for a side that is an organisation, by account. */
  readonly signers: ReadonlyMap<string, Byline>;
  /** The title of the request, if the list that led here has it. */
  readonly title: string;
};

/** Reads the terms of `request` and what names whoever stands in them. */
export async function readShown(
  api: AccountApi,
  request: string,
  organisation: string | null,
): Promise<Outcome<Shown>> {
  const [answer, own] = await Promise.all([
    api.collaborations.of(organisation).readTerms(request),
    organisation === null ? null : api.organisations.read(organisation),
  ]);
  if (!answer.ok) return answer;
  if (own?.ok === false) return own;
  const { side, versions, organisations } = answer.value;
  const { received, sent } = storesFor(api).requests.of(organisation);
  const lists = [received, sent].flatMap((list) => list.getSnapshot().items);
  const asked = lists.find(({ id }) => id === request);
  const title = asked?.title ?? "";
  const account =
    versions.find(({ terms }) => terms !== null)?.terms?.accounts[otherSide(side)] ??
    (versions.length === 0 ? asked?.account : null) ??
    null;
  const others =
    account === null ? [] : [{ account, isOrganisation: organisations[otherSide(side)] }];
  const signed = SIDES.filter((of) => organisations[of]).flatMap((of) =>
    versions.flatMap(({ signers }) => signers[of] ?? []),
  );
  const [named, signers] = await Promise.all([sidesOf(api, others), bylinesOf(api, signed)]);
  const other = named.get(account ?? "") ?? null;
  const isOwner = own?.value.role === "owner";
  return {
    ok: true,
    value: { ...answer.value, title, other, own: own?.value.name ?? null, isOwner, signers },
  };
}

/** What the page shows, with the commission the hub would write beside prices, `null` while it takes none. */
type Page = Shown & { readonly commission: number | null };

async function readPage(
  api: AccountApi,
  request: string,
  organisation: string | null,
): Promise<Outcome<Page>> {
  const [shown, stand] = await Promise.all([
    readShown(api, request, organisation),
    api.collaborations.of(organisation).readParts(request),
  ]);
  if (!shown.ok) return shown;
  if (!stand.ok) return stand;
  return { ok: true, value: { ...shown.value, commission: stand.value.commission ?? null } };
}

/**
 * The terms of one accepted request: the newest version, what it changes, who
 * signed it and which version holds. The words are the ones a signature
 * covers, and "signed" and "holds" are what this device verified. Below them
 * the person signs the newest version, or writes a new one, in place. Once a
 * moderator removed the request, one sentence says so in the place of both, the
 * same for the two sides, and what both signed stays.
 */
export function TermsScreen({
  api,
  request,
  organisation = null,
}: {
  api: AccountApi;
  request: string;
  /** For which organisation the account acts, if it is not a side itself. */
  organisation?: string | null;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(requestsPath(organisation));
  // Going back keeps the draft while the page is open. Only "Cancel" drops it.
  const [draft, setDraft] = useState<TermsDraft | null>(null);
  const [opened, setWriting] = useState(false);
  const [answer, again] = useRead(
    useCallback(() => readPage(api, request, organisation), [api, request, organisation]),
    false,
  );
  // A draft for a request that was removed meanwhile has nowhere to go.
  const isRemoved = answer?.ok === true && answer.value.removed;
  const writing = opened && !isRemoved;
  const isUnsent = draft !== null && !isRemoved;
  // Going back from the form only closes it.
  useUnloadGuard(isUnsent && writing);
  useFormGuard(isUnsent && !writing);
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
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "collaborations.terms.title" })}
        </Text>
      </View>
      {children}
    </ActionScreen>
  );
  const change = useChange(again);
  const last = useRef<Page>(null);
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
  const { other, own, versions, project, side, holds, title, removed, commission } = shown;
  const payers = SIDES.filter((of) => shown.organisations[of]);
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const newest = versions[0];
  // Also what stands on the hub's word alone: its parts can have begun.
  const unproven = unprovenOf(shown);
  const stands = unproven ?? holds;
  // The way back to terms that hold is to sign those words again, not newer ones.
  const model = versions.find(({ number }) => number === unproven) ?? newest;
  const write = (input: TermsInput) =>
    void change.run(
      async () => {
        const written = await api.collaborations.of(organisation).writeTerms(request, input);
        if (written.ok) await again();
        return written;
      },
      () => {
        setDraft(null);
        close();
        storesFor(api).announcer.say("collaborations.write.said", { number: input.number });
      },
    );
  if (writing && draft !== null) {
    const newer = newest !== undefined && newest.number > draft.base ? newest : null;
    return page(
      <>
        {/* Nobody replaces words they have not seen. */}
        {newer !== null && (
          <Newer {...{ who }} newest={newer} base={versions.find((v) => v.number === draft.base)} />
        )}
        <TermsForm
          {...{ draft, side, change, payers, commission, newer }}
          who={whoOf(shown, intl, "collaborations.write.otherSide")}
          named={who}
          number={(newest?.number ?? 0) + 1}
          held={versions.find(({ number }) => number === stands)?.terms ?? null}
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
  }
  return page(
    <>
      {own !== null && <ActsFor name={own} />}
      {other !== null && (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "collaborations.terms.with" })}
          </Text>
          <BylineView byline={personByline(other, intl, linkTo)} />
        </View>
      )}
      {removed && <Text>{intl.formatMessage({ id: "collaborations.removed" })}</Text>}
      {newest === undefined ? (
        !removed && <Text>{intl.formatMessage({ id: "collaborations.terms.none" })}</Text>
      ) : (
        <Versions {...{ api, request, organisation, shown, change, who }} read={again} />
      )}
      {/* What this app cannot show, nobody replaces unseen, nor prices that the hub would not take again. */}
      {newest?.terms !== null &&
        ((model?.terms?.payment ?? null) === null || commission !== null) &&
        !removed && (
          <PillButton
            label={intl.formatMessage({
              id: newest === undefined ? "collaborations.write.first" : "collaborations.write.new",
            })}
            onPress={() => {
              change.clear();
              const words = draftOf(model?.terms ?? null, title, side, payers, intl);
              setDraft(draft ?? { ...words, base: newest?.number ?? 0 });
              setWriting(true);
            }}
            disabled={change.busy}
          />
        )}
      {stands !== null && (
        <PillButton
          label={intl.formatMessage({
            id: newest?.terms?.monthly
              ? "collaborations.partnership.open"
              : "collaborations.parts.open",
          })}
          {...linkTo(partsPath(request, organisation))}
        />
      )}
      {MESSAGES_OFFERED && (
        <PillButton
          label={intl.formatMessage({ id: "collaborations.thread.title" })}
          {...linkTo(threadHref(request, organisation))}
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
            href={reportRequestHref(request, organisation)}
            labels="reportRequest"
            name={title || (newest?.terms?.title ?? "")}
          />
        )}
    </>,
  );
}

/** Names the sides for the reader, the other one with `nobody` if it has no profile. */
export function whoOf({ side, other }: Shown, intl: IntlShape, nobody: MessageId): Who {
  return (of) => {
    if (of === side) return null;
    if (other?.page?.name != null) return organisationLine(other.page.name, intl);
    return other?.byline.kind === "profile"
      ? personLine(other.byline, intl)
      : intl.formatMessage({ id: nobody });
  };
}

/** So that nobody takes it for a person of that name. */
const organisationLine = (name: string, intl: IntlShape) =>
  intl.formatMessage({ id: "collaborations.terms.organisation" }, { name: isolate(name) });

export function personLine(byline: Byline, intl: IntlShape): string {
  if (byline.kind !== "profile") return intl.formatMessage({ id: "people.noProfile" });
  // With the handle, which is nobody else's, also if somebody calls themselves "you".
  const values = {
    name: isolate(nameOf(byline, intl)),
    handle: isolate(byline.profile.handle),
  };
  return intl.formatMessage({ id: "collaborations.terms.person" }, values);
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
  readonly organisation: string | null;
  readonly change: Change;
  /** Reads the terms again. */
  readonly read: () => Promise<unknown>;
};

/** The newest version, or the one whose parts run, with the way to the other of the two. */
function Versions({
  api,
  request,
  organisation,
  shown,
  change,
  who,
  read,
}: Signing & { shown: Shown; who: Who }) {
  const intl = useIntl();
  const { side, versions, holds, project, own } = shown;
  const stands = unprovenOf(shown) ?? holds;
  const [showsHolding, setShowsHolding] = useState(false);
  const start = useRef<FocusTarget>(null);
  const holding = versions.find(({ number }) => number === stands);
  const newest = versions[0];
  const version = (showsHolding && holding) || newest;
  if (version === undefined || newest === undefined) return null;
  const { number, writtenBy, writtenAt, note, terms, signatures } = version;
  // What signing would change: against what holds, otherwise against the version before.
  // What holds itself has nobody left to sign it.
  const before =
    version === newest && version !== holding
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
        <Signatures {...{ version, who, shown }} reader={api.account} />
        <Holds {...{ version, versions, holds }} />
        {holding !== undefined && holding !== newest && (
          <PillButton
            label={
              showsHolding
                ? intl.formatMessage({ id: "collaborations.terms.showNewest" })
                : intl.formatMessage(
                    { id: "collaborations.terms.showHolding" },
                    { number: holding.number, isSure: !hasGone(holding) },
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
            <Changes
              {...{ version, before, writer }}
              isHolding={before === holding}
              isSure={!hasGone(before)}
            />
          )}
          <TermsText {...{ terms, who }} before={before?.terms ?? null} />
          {/* Never under the version that holds: it has both signatures. */}
          {signatures[side] === "missing" && terms.payment?.payer === side && organisation && (
            <PayerSetUp {...{ api, organisation, own }} isOwner={shown.isOwner} signs />
          )}
          {signatures[side] === "missing" && (
            <Sign
              key={number}
              {...{ api, request, organisation, change, read, side, version, project, own }}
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
  version,
  shown,
  who,
  reader,
}: {
  version: TermsVersion;
  shown: Shown;
  who: Who;
  /** The account that reads. */
  reader: string;
}) {
  const intl = useIntl();
  const { signatures, signers } = version;
  const { side, own, organisations, signers: named } = shown;
  return [side, otherSide(side)].map((of) => {
    const name = of === side && own !== null ? organisationLine(own, intl) : who(of);
    const state = signatures[of];
    const signer = signers[of];
    const byline = organisations[of] && state === "verified" ? named.get(signer ?? "") : undefined;
    return (
      <Fragment key={of}>
        <Text>
          {name === null
            ? intl.formatMessage({ id: SIGNED.you[state] })
            : intl.formatMessage({ id: SIGNED.other[state] }, { who: name })}
        </Text>
        {/* Only the hub says that they may, so the reader learns who it was. */}
        {byline !== undefined && (
          <Text>
            {signer === reader
              ? intl.formatMessage({ id: "collaborations.terms.signedByYou" })
              : intl.formatMessage(
                  { id: "collaborations.terms.signedBy" },
                  { person: personLine(byline, intl) },
                )}
          </Text>
        )}
        <SignerCameBack {...{ shown, of }} signed={version} />
      </Fragment>
    );
  });
}

/** Whether only the hub says that a side signed the version, because the account is deleted. */
const hasGone = ({ signatures }: TermsVersion) => Object.values(signatures).includes("gone");

/** Whether both sides signed the version, one of them by the word of the hub alone. */
const standsUnsure = (version: TermsVersion) =>
  hasGone(version) &&
  Object.values(version.signatures).every((state) => state === "gone" || state === "verified");

function Holds({
  version,
  versions,
  holds,
}: {
  version: TermsVersion;
  versions: readonly TermsVersion[];
  holds: number | null;
}) {
  const intl = useIntl();
  // Of a deleted account only the hub says that it signed, so the app says neither
  // that such a version holds nor, while it can, that none does.
  const isUnsure = versions.some((of) => of.number >= (holds ?? 0) && standsUnsure(of));
  if (isUnsure) return null;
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
  organisation,
  own,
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
  /** The name of the organisation the person signs for, if they do. */
  own: string | null;
  who: string;
  /** Runs once the page shows the signature. */
  signed: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(change.failed);
  const { number, terms } = version;
  // Prices make the project public later (section 5 of decision 0011).
  const made = terms?.payment == null ? "none" : terms.monthly === null ? "paid" : "partnership";
  const theirs = version.signatures[otherSide(side)];
  if (theirs === "failed" || theirs === "gone")
    return <Text>{intl.formatMessage({ id: "collaborations.sign.unconfirmed" })}</Text>;
  const sign = () =>
    void change.run(
      async () => {
        const answer = await api.collaborations.of(organisation).signTerms(request, side, version);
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
      question={[
        ...(own === null
          ? []
          : [
              intl.formatMessage({ id: "collaborations.sign.for" }, { organisation: isolate(own) }),
            ]),
        intl.formatMessage(
          { id: `collaborations.sign.${theirs === "verified" ? "holds" : "waits"}` },
          { number, who, project: project === null ? made : "made" },
        ),
      ].join(" ")}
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
  isSure,
}: {
  version: TermsVersion;
  before: TermsVersion;
  /** Who wrote `version`, `null` for the reader. */
  writer: string | null;
  isHolding: boolean;
  /** Whether this device verified both signatures of `before`, if it holds. */
  isSure: boolean;
}) {
  const intl = useIntl();
  const { number } = before;
  const id =
    version.terms === null || before.terms === null
      ? "collaborations.terms.notCompared"
      : saysTheSame(version.terms, before.terms, intl)
        ? "collaborations.terms.same"
        : isHolding && isSure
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
