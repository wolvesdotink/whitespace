import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { Section } from "../members/Section";
import { type Change, ChangeNotice, useChange } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView } from "../page/Timeline";
import { bylineOf, nameOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { ReportPageLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { RequestList, RequestsFrom } from "./api";
import type { EndedEntry, RequestEntry } from "./requests";
import { reportRequestHref, termsHref } from "./routes";

const wordsOf = (list: RequestList | "ended") =>
  ({
    empty: `collaborations.${list}.empty`,
    rule: "collaborations.rule",
    loading: "collaborations.loading",
    more: "collaborations.more",
    loadingMore: "collaborations.loadingMore",
  }) as const;

const REQUESTS_FROM: HeldSetting<RequestsFrom> = {
  choices: (["everyone", "verified_organisations", "following", "nobody"] as const).map(
    (value) => ({
      value,
      label: `collaborations.from.${value}`,
      holds: `collaborations.fromNow.${value}`,
    }),
  ),
  read: (api) => api.collaborations.readRequestsFrom(),
  save: (api, wanted) => api.collaborations.setRequestsFrom(wanted),
};

/** What a person does with an open request. Accepting binds to nothing, so it asks nothing. */
type Act = "accept" | "decline" | "takeBack";

/**
 * The requests to work together: those that wait for an answer of this account
 * among the ones it received, and what became of the ones it sent. Both lists
 * are read when the page opens. Who may ask, and the requests to the account
 * that ended, are read once their buttons open them. No number of any, for
 * anyone.
 */
export function RequestsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const { announcer, requestsReceived, requestsSent } = storesFor(api);
  const { first } = useSnapshot(requestsReceived);
  const [choosing, setChoosing] = useState(false);
  const [showsEnded, setShowsEnded] = useState(false);
  const receivedStart = useRef<FocusTarget>(null);
  const sentStart = useRef<FocusTarget>(null);
  const read = useCallback(() => {
    void requestsReceived.refresh();
    void requestsSent.refresh();
  }, [requestsReceived, requestsSent]);
  useEffect(read, [read]);
  const change = useChange(read);
  const run = ({ id, title }: RequestEntry, act: Act) =>
    void change.run(
      () =>
        act === "takeBack"
          ? api.collaborations.takeBackRequest(id)
          : api.collaborations.answerRequest(id, act),
      () => {
        if (act === "takeBack") requestsSent.filter((item) => item.id !== id);
        else {
          const state = act === "accept" ? "accepted" : "declined";
          requestsReceived.update(id, (item) => ({ ...item, state }));
        }
        // The buttons that were pressed are gone.
        focus((act === "takeBack" ? sentStart : receivedStart).current);
        announcer.say(`collaborations.said.${act}`, { title: isolate(title) });
      },
    );
  const part = (list: RequestList) => (
    <Section
      title={intl.formatMessage({ id: `collaborations.${list}.title` })}
      start={list === "sent" ? sentStart : receivedStart}
    >
      <PagedEntries
        list={list === "sent" ? requestsSent : requestsReceived}
        words={wordsOf(list)}
        testID={`requests-${list}`}
      >
        {(request) => (
          <RequestPanel
            key={request.id}
            {...{ list, request, change }}
            run={(act) => run(request, act)}
          />
        )}
      </PagedEntries>
      {list === "received" && (
        <>
          <PillButton
            label={intl.formatMessage({ id: "collaborations.ended.open" })}
            expanded={showsEnded}
            onPress={() => setShowsEnded(!showsEnded)}
          />
          {showsEnded && <EndedRequests api={api} />}
        </>
      )}
    </Section>
  );
  return (
    <ActionScreen
      testID="requests"
      back={leave}
      {...(change.failed !== null && { actions: <ChangeNotice change={change} /> })}
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "collaborations.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "collaborations.intro" })}</Text>
      <Panel gap="lg">
        <PillButton
          label={intl.formatMessage({ id: "collaborations.from.open" })}
          expanded={choosing}
          onPress={() => setChoosing(!choosing)}
        />
        {choosing && (
          <HeldChoice
            api={api}
            setting={REQUESTS_FROM}
            question="collaborations.from.question"
            description={["collaborations.from.means"]}
            testID="requests-from"
          />
        )}
      </Panel>
      {part("received")}
      {/* Later than the part above it, so nothing moves under a finger. */}
      {first.kind !== "idle" && first.kind !== "loading" && part("sent")}
    </ActionScreen>
  );
}

function RequestPanel({
  list,
  request,
  change: { busy, failed },
  run,
}: {
  list: RequestList;
  request: RequestEntry;
  change: Change;
  run: (act: Act) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { id, brief, state, account, other, expires_at, removed = false } = request;
  const { confirming, ask, cancel, trigger } = useConfirmation(failed);
  // The words of an account go with it, and with a decision that removed them.
  const title =
    request.title ||
    intl.formatMessage({
      id: removed ? "collaborations.removedTitle" : "collaborations.wordsDeleted",
    });
  // What the person who sent a request takes back, the other declines.
  const no = list === "sent" ? "takeBack" : "decline";
  const named = { title: isolate(title) };
  const buttonFor = (act: Act) => {
    const { label, name } = NAMED_LABELS[`${act}Request`];
    return {
      label: intl.formatMessage({ id: label }),
      name: intl.formatMessage({ id: name }, named),
    };
  };
  const who = other === null ? "" : isolate(nameOf(other, intl));
  return (
    <Panel testID="request">
      <Asked {...{ list, title, brief, account, other }} sentAt={request.sent_at} />
      <Text tone="muted">
        {intl.formatMessage({ id: STATES[state] }, { date: dateOf(expires_at) })}
      </Text>
      {removed && state === "accepted" && (
        <Text>{intl.formatMessage({ id: "collaborations.removed" })}</Text>
      )}
      {state === "accepted" && (
        <PillButton
          label={intl.formatMessage({ id: NAMED_LABELS.openTerms.label })}
          name={intl.formatMessage({ id: NAMED_LABELS.openTerms.name }, named)}
          {...linkTo(termsHref(id))}
        />
      )}
      {state !== "open" ? null : confirming ? (
        <Confirm
          question={intl.formatMessage({ id: `collaborations.${no}Confirm` }, { name: who })}
          confirmLabel={buttonFor(no).label}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={() => run(no)}
          onCancel={cancel}
          busy={busy}
          inScroll
        />
      ) : (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton ref={trigger} {...buttonFor(no)} onPress={ask} disabled={busy} />
          {list === "received" && (
            <PillButton {...buttonFor("accept")} onPress={() => run("accept")} disabled={busy} />
          )}
        </View>
      )}
      {/* A removed one, or one of a deleted account, has no words left to report. */}
      {list === "received" && request.title !== "" && (
        <ReportPageLink href={reportRequestHref(id)} labels="reportRequest" name={title} />
      )}
    </Panel>
  );
}

/** What a request says, with who is on its other side and when it was sent. */
function Asked({
  list,
  title,
  brief,
  account,
  other,
  sentAt,
}: Pick<RequestEntry, "title" | "brief" | "other"> & {
  account: string | null | undefined;
  list: RequestList;
  sentAt: number;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <>
      <Text variant="label" level={3}>
        {title}
      </Text>
      <View>
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: `collaborations.${list}.who` }, { date: dateOf(sentAt) })}
        </Text>
        {other === null ? (
          <Text>{intl.formatMessage({ id: "money.list.deleted" })}</Text>
        ) : (
          <BylineView
            byline={bylineOf(other, intl, (handle) =>
              linkTo(pageHref(handle, account ?? undefined)),
            )}
          />
        )}
      </View>
      {brief !== "" && <Text>{brief}</Text>}
    </>
  );
}

/**
 * The requests to the account that it can answer no more, read each time they
 * open, to read and to report. The hub gives no reason for an end, and the app
 * has none to show: one that the other side ended by a block looks like any.
 */
function EndedRequests({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const { requestsEnded } = storesFor(api);
  useEffect(() => void requestsEnded.refresh(), [requestsEnded]);
  return (
    <>
      <Text>{intl.formatMessage({ id: "collaborations.ended.means" })}</Text>
      <PagedEntries list={requestsEnded} words={wordsOf("ended")} testID="requests-ended">
        {({ id, title, sent_at, ...request }: EndedEntry) => (
          <Panel key={id} testID="ended-request">
            <Asked list="received" {...request} title={title} sentAt={sent_at} />
            <ReportPageLink href={reportRequestHref(id)} labels="reportRequest" name={title} />
          </Panel>
        )}
      </PagedEntries>
    </>
  );
}

/** Where a request stands. The lists leave out those that nobody answered. */
const STATES = {
  open: "collaborations.state.open",
  accepted: "collaborations.state.accepted",
  declined: "collaborations.state.declined",
  withdrawn: "collaborations.state.ended",
  expired: "collaborations.state.ended",
} as const satisfies Record<RequestEntry["state"], MessageId>;
