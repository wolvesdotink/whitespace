// The Transparency section, for `read_staff_log`: a year as the hub counts it now, beside
// what everybody reads of it, and for an owner the step that publishes it for good.

import { type components, countryName, kindsOf, roundedTime } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { RULES, sentWith } from "../moderation/decision";
import { SendControls, useSending } from "../moderation/form";
import { Heading } from "../screens/Heading";
import { readsMeAgain, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Draft = components["schemas"]["TransparencyDraft"];
type Counted = components["schemas"]["Tally"];

const REPORTED = [
  ...(["reports", "decisions", "measures", "complaints", "complaint_decisions"] as const),
  "taken_back",
] as const;
const ORDERED = ["orders", "order_countries", "order_effects", "order_answers"] as const;
const ENDED = ["orders_ended", "content_back", "crime_reports"] as const;
const DECIDED = [...REPORTED, "known_images", "appeals", "appeal_decisions", "reviewer"] as const;
const TALLIES = [...DECIDED, ...ORDERED, ...ENDED] as const;
/** The public ones have no total only where the year was published before the hub counted orders. */
const OF_ORDERS: readonly string[] = [...ORDERED, ...ENDED];

const WORDS = {
  submit: "transparency.publish",
  cancel: "transparency.cancel",
  confirm: "transparency.confirm",
  sending: "transparency.publishing",
  lost: "transparency.lost",
} as const;

/** The hub's codes for a year it has no numbers of. */
const UNKNOWN = ["malformed", "year_not_counted"] as const;

export default function Transparency() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const { permissions } = step.me;
  const allowed = sectionsFor(permissions).some((section) => section.href === "/transparency");
  return (
    <>
      <Heading key={String(allowed)}>{t("transparency.title")}</Heading>
      {allowed ? (
        <Years client={step.client} owner={permissions.includes("manage_staff")} />
      ) : (
        <Text>{t("transparency.not_in_role")}</Text>
      )}
    </>
  );
}

/** A year at a time, first the last one that is over by this device's clock: the one to publish. */
function Years({ client, owner }: { client: StaffClient; owner: boolean }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { readMe, announce } = useDevice();
  const [typed, setTyped] = useState(() => String(new Date().getUTCFullYear() - 1));
  // A new object reads the year again.
  const [shown, setShown] = useState({ year: typed });
  const [read, setRead] = useState<Draft | AdminMessageId>("loading");
  const draft = typeof read === "string" ? null : read;
  const state = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    const abort = new AbortController();
    setRead("loading");
    void client.transparency(shown.year, abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      if (answer.ok) {
        setRead(answer.data);
        return announce("transparency.shown");
      }
      const { error } = answer;
      const known = error.kind !== "problem" || !UNKNOWN.some((code) => error.is(code));
      if (error.kind === "request" || !known) return setRead("transparency.unknown");
      const refusal = refusalOf(error);
      setRead(refusal);
      if (readsMeAgain(refusal)) void readMe();
    });
    return () => abort.abort();
  }, [client, shown, readMe, announce]);
  const sending = useSending(
    (year: string, signal) => client.publishTransparency(year, signal),
    (error) =>
      sentWith<never>(error, (problem) =>
        problem.is("year_not_over")
          ? { kind: "refused", refusal: "transparency.not_over", certain: true }
          : null,
      ),
    {
      done: ({ numbers, published_at }) => {
        announce("transparency.done");
        if (draft !== null) setRead({ ...draft, public: numbers, published_at });
        sending.reset();
        // The question goes, so focus moves to the sentence that says the year is published.
        webElement(state.current)?.focus();
      },
      // The hub answers a published year with the first, and names no field.
      first: () => undefined,
      field: () => undefined,
    },
  );
  const locked = owner && sending.stage.kind !== "editing";
  const owned = useRef(owner);
  useEffect(() => {
    // The button goes with the role, so focus moves to the sentence that says who can publish.
    if (owned.current && !owner) webElement(state.current)?.focus();
    owned.current = owner;
  }, [owner]);
  const show = () => {
    sending.clear();
    setShown({ year: typed.trim() });
  };
  const day = (at: string | number) => intl.formatDate(at, { dateStyle: "long", timeZone: "UTC" });
  return (
    <>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <Text>{t("transparency.intro")}</Text>
          <TextField
            label={t("transparency.field")}
            hint={t("transparency.field_hint")}
            value={typed}
            onChangeText={setTyped}
            onSubmitEditing={show}
            disabled={locked}
          />
          <View style={{ alignItems: "flex-start" }}>
            <PillButton label={t("transparency.show")} onPress={show} disabled={locked} />
          </View>
          {read === "loading" && <Text>{t(read)}</Text>}
          {typeof read === "string" && read !== "loading" && <Notice text={t(read)} />}
        </View>
      </Panel>
      {draft !== null && (
        <Panel>
          <View style={{ gap: theme.space.lg }}>
            <Text variant="title" level={2}>
              {t("transparency.year", { year: shown.year })}
            </Text>
            <View ref={state} tabIndex={-1}>
              <Text>
                {draft.published_at == null
                  ? t("transparency.open", { owner: owner ? "yes" : "no" })
                  : t("transparency.published", { day: day(draft.published_at * 1000) })}
              </Text>
            </View>
            <Text>
              {t("transparency.reviewer_from", { day: day(draft.exact.reviewer_counted_from) })}
            </Text>
            {owner && draft.published_at == null && (
              <SendControls
                sending={sending}
                question={(year) => t("transparency.question", { year })}
                words={WORDS}
                values={{}}
                onSubmit={() => sending.ask(shown.year)}
              />
            )}
          </View>
        </Panel>
      )}
      {draft !== null &&
        TALLIES.map((name) => {
          const { [name]: exact } = draft.exact;
          const { [name]: everybody } = draft.public;
          return exact && everybody && <Tally key={name} {...{ name, exact, everybody }} />;
        })}
    </>
  );
}

/** Each number of a tally, with what everybody reads in its place. */
function Tally(props: { name: (typeof TALLIES)[number]; exact: Counted; everybody: Counted }) {
  const { name, exact, everybody } = props;
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const count = (number: number) => intl.formatNumber(number);
  const half = ({ median_seconds: median }: Counted) =>
    median == null ? null : t("transparency.within", roundedTime(median));
  const leftOut = t("transparency.left_out");
  const hidden = everybody.total !== 0 && Object.keys(everybody.kinds).length === 0;
  const few = t(OF_ORDERS.includes(name) ? "transparency.nothing" : "transparency.few");
  const all = everybody.total == null ? few : count(everybody.total);
  const lines = [["all", t("transparency.all"), count(exact.total ?? 0), all]];
  const time = half(exact);
  if (time !== null) {
    const shown = half(everybody) ?? (hidden ? leftOut : t("transparency.nothing"));
    lines.push(["half", t("transparency.half", { said: name }), time, shown]);
  }
  for (const { id, kind, what, number } of kindsOf(exact.kinds)) {
    const rule = RULES.find((known) => known === what);
    const word = rule ? t(`category.${rule}`) : t("transparency.reason", { reason: what });
    // A kind that came up only after the year was published counts none there.
    const shown = hidden ? leftOut : count(everybody.kinds[id] ?? 0);
    const label =
      name === "order_countries"
        ? countryName(id, intl.locale)
        : t("transparency.kind", { kind, what: word });
    lines.push([id, label, count(number), shown]);
  }
  const title = t(`transparency.tally.${name}`);
  return (
    <Panel>
      <View style={{ gap: theme.space.sm }}>
        <Text variant="title" level={3}>
          {title}
        </Text>
        <View role="list" aria-label={title} style={{ gap: theme.space.xs }}>
          {lines.map(([id, label = "", number = "", shown = ""]) => (
            <Text key={id} role="listitem">
              {t("transparency.line", { name: label, exact: number, shown })}
            </Text>
          ))}
        </View>
      </View>
    </Panel>
  );
}
