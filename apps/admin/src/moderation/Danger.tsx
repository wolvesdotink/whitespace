// The box on every case that says what to do when a life is in danger, with
// what moderators told the police about the case and the form that notes it.
// The operator's own numbers belong on paper: nobody signs in to look one up.

import { type StaffClient, systemClock } from "@whitespace/crypto";
import { Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Quoted } from "./content";
import {
  bodyOf,
  type CrimeReport,
  type CrimeReportView,
  type Draft,
  errorAt,
  type Field,
  inDanger,
  sentOf,
} from "./crime";
import { SendControls, useSending } from "./form";
import { pathOf, timeText } from "./order";
import { type CaseView, when } from "./words";

const STEPS = [
  "danger.now",
  "danger.crime",
  "danger.terror",
  "danger.send",
  "danger.silence",
] as const;

export function Danger({
  client,
  view,
  onNoted,
}: {
  client: StaffClient;
  view: CaseView;
  onNoted: (note: CrimeReportView) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const [open, setOpen] = useState(() => inDanger(view));
  const theme = useTheme();
  const path = pathOf(view.content);
  const notes = view.crime_reports ?? [];
  const last = useRef<ComponentRef<typeof View>>(null);
  // The form goes with what it noted, so focus moves to the note, which stands last.
  const [noted, setNoted] = useState(0);
  useEffect(() => {
    if (noted > 0) webElement(last.current)?.focus();
  }, [noted]);
  return (
    <Panel gap="lg" testID="danger">
      <Text variant="title" level={2}>
        {t("danger.title")}
      </Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={t(open ? "danger.hide" : "danger.show")}
          expanded={open}
          onPress={() => setOpen(!open)}
        />
      </View>
      {open && STEPS.map((step) => <Text key={step}>{t(step)}</Text>)}
      {open && path !== null && <Text selectable>{t("danger.link", { path })}</Text>}
      {notes.map(({ noted_at, report, staff }, index) => (
        // No two notes of a case say the same.
        <View
          key={JSON.stringify(report)}
          ref={index === notes.length - 1 ? last : null}
          tabIndex={-1}
          testID="danger-note"
        >
          <Text>
            {t("danger.told", {
              at: when(intl, report.reported_at),
              noted: when(intl, noted_at),
              staff,
            })}
          </Text>
          <Quoted label={t("danger.authority")} text={report.authority} />
          {report.reference != null && (
            <Quoted label={t("danger.reference")} text={report.reference} />
          )}
          <Quoted label={t("danger.sent")} text={report.sent} />
        </View>
      ))}
      {/* Hidden, not gone: it keeps what somebody wrote, and an answer still on its way. */}
      <View style={{ gap: theme.space.lg, display: open ? "flex" : "none" }}>
        <NoteForm
          client={client}
          caseId={view.case_id}
          onNoted={(note) => {
            onNoted(note);
            setNoted((times) => times + 1);
          }}
        />
      </View>
    </Panel>
  );
}

/** A button that opens the form for what was told to the police. */
function NoteForm({
  client,
  caseId,
  onNoted,
}: {
  client: StaffClient;
  caseId: string;
  onNoted: (note: CrimeReportView) => void;
}) {
  const t = useText();
  const { announce } = useDevice();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const form = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(
    (body: CrimeReport, signal) => client.noteCrimeReport(caseId, body, signal),
    sentOf,
    {
      done: (note: CrimeReportView) => {
        announce("danger.noted");
        setDraft(null);
        sending.reset();
        onNoted(note);
      },
      first: () => undefined,
      field: (field) => setErrors([field]),
    },
  );
  const open = draft !== null;
  useEffect(() => {
    if (open) webElement(form.current)?.focus();
  }, [open]);
  if (draft === null) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={t("danger.note")}
          onPress={() =>
            setDraft({ authority: "", reference: "", reported: timeText(systemClock()), sent: "" })
          }
        />
      </View>
    );
  }
  const text = (field: Field, label: string, hint: string, multiline = false) => {
    const error = errorAt(field, errors);
    return (
      <TextField
        testID={`danger-${field}`}
        label={label}
        hint={hint}
        {...(error !== undefined && { error: t(error) })}
        value={draft[field]}
        onChangeText={(value) => {
          setDraft({ ...draft, [field]: value });
          setErrors(errors.filter((wrong) => wrong !== field));
          sending.clear();
        }}
        multiline={multiline}
        autoCorrect={false}
        disabled={sending.stage.kind !== "editing"}
      />
    );
  };
  const ask = () => {
    const body = bodyOf(draft);
    if ("sent" in body) sending.ask(body);
    else setErrors(body);
  };
  return (
    <>
      <View ref={form} tabIndex={-1}>
        <Text>{t("danger.note_hint")}</Text>
      </View>
      {text("authority", t("danger.authority"), t("orders.authority_hint"))}
      {text("reported", t("danger.reported"), t("information.time_hint"))}
      {text("reference", t("danger.reference"), t("danger.reference_hint"))}
      {text("sent", t("danger.sent"), t("danger.sent_hint"), true)}
      <SendControls
        sending={sending}
        question={() => t("danger.question")}
        words={{
          submit: "danger.submit",
          confirm: "danger.confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        onSubmit={ask}
      />
    </>
  );
}
