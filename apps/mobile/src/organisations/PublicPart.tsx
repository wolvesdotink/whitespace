import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { type FocusTarget, focus } from "../components/focus";
import { useFormGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { FormButtons, Warning } from "../members/form";
import { VOICES_OFFERED } from "../members/offered";
import { Section } from "../members/Section";
import { type Change, useEntered, useRefusedField } from "../members/useChange";
import { PageFollowers, WayToPage } from "../members/WayToPage";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { isPublic, type LegalNotice, type Organisation, type WebsiteCode } from "./api";
import { CodePlaces } from "./CodePlaces";
import { organisationPageHref } from "./routes";
import { NoticeText } from "./WebsiteMark";

/** What the parts an owner changes the page in take. */
type PartProps = {
  api: AccountApi;
  page: Organisation;
  change: Change;
  /** Shows what a change made of the page. */
  edit: (edit: (current: Organisation) => Organisation) => void;
};

/**
 * What a member sees of the public page: the way to it once there is one,
 * that a moderator removed it or only that it is not there now, and for an owner what makes it public, with
 * what is still missing.
 */
export function PublicPart(props: PartProps) {
  const { page } = props;
  const intl = useIntl();
  const start = useRef<FocusTarget>(null);
  const owner = page.role === "owner";
  if (!isPublic(page) && !owner && !page.pageDown) return null;
  return (
    <Section title={intl.formatMessage({ id: "organisation.publicPage" })} start={start}>
      {page.pageRemoved ? (
        <Text testID="organisation-removed">
          {(
            [
              "organisation.pageRemoved",
              VOICES_OFFERED ? "organisation.pageRemovedVoice" : "organisation.pageRemovedWhy",
            ] as const
          )
            .map((id) => intl.formatMessage({ id }))
            .join(" ")}
        </Text>
      ) : page.pageDown ? (
        <Text testID="organisation-down">
          {intl.formatMessage({ id: "organisation.pageDown" })}
        </Text>
      ) : isPublic(page) ? (
        <>
          <Text>{intl.formatMessage({ id: "organisation.isPublic" })}</Text>
          <WayToPage href={organisationPageHref(page.id)} />
          {VOICES_OFFERED && <PageFollowers api={props.api} id={page.id} />}
        </>
      ) : (
        <View testID="organisation-missing">
          <Text>{intl.formatMessage({ id: "organisation.notPublic" })}</Text>
          {page.legalNotice === null && (
            <Text>{intl.formatMessage({ id: "organisation.missingNotice" })}</Text>
          )}
          {page.website === null && (
            <Text>{intl.formatMessage({ id: "organisation.missingWebsite" })}</Text>
          )}
          <Text>{intl.formatMessage({ id: "organisation.missingCheck" })}</Text>
        </View>
      )}
      {owner && (
        <>
          <NoticePanel {...props} />
          <WebsitePanel {...props} toStart={() => focus(start.current)} />
        </>
      )}
    </Section>
  );
}

function NoticePanel({ api, page, change, edit }: PartProps) {
  const intl = useIntl();
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const { legalNotice } = page;
  const save = (notice: LegalNotice) =>
    change.run(
      () => api.organisations.setLegalNotice(page.id, notice),
      (saved) => {
        edit(() => saved);
        cancel();
        storesFor(api).announcer.say("organisation.noticeSaved");
      },
    );
  return (
    <Panel gap="lg" testID="legal-notice">
      <Text variant="title" level={3}>
        {intl.formatMessage({ id: "organisation.notice" })}
      </Text>
      {editing ? (
        <>
          <Warning
            testID="notice-warning"
            id={isPublic(page) ? "organisation.noticeShows" : "organisation.noticeWillShow"}
          />
          <NoticeForm
            notice={legalNotice ?? { entity: "", address: "", contact: "" }}
            change={change}
            save={(notice) => void save(notice)}
            cancel={cancel}
          />
        </>
      ) : (
        <>
          {legalNotice === null ? (
            <Text tone="muted">{intl.formatMessage({ id: "organisation.noticeWhat" })}</Text>
          ) : (
            <NoticeText notice={legalNotice} />
          )}
          <PillButton
            ref={trigger}
            label={intl.formatMessage({
              id: legalNotice === null ? "organisation.setNotice" : "organisation.changeNotice",
            })}
            onPress={ask}
            disabled={change.busy}
          />
        </>
      )}
    </Panel>
  );
}

function NoticeForm({
  notice,
  change,
  save,
  cancel,
}: {
  notice: LegalNotice;
  change: Change;
  save: (notice: LegalNotice) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useEntered(change, notice);
  useFormGuard(
    typed.entity !== notice.entity ||
      typed.address !== notice.address ||
      typed.contact !== notice.contact,
  );
  const entity = useRefusedField(change, ["invalid_legal_entity"]);
  const address = useRefusedField(change, ["invalid_legal_address"]);
  const contact = useRefusedField(change, ["invalid_legal_contact"]);
  const field = (part: keyof LegalNotice) => ({
    testID: `notice-${part}`,
    label: intl.formatMessage({ id: `organisation.notice.${part}` }),
    hint: intl.formatMessage({ id: `organisation.noticeHint.${part}` }),
    value: typed[part],
    onChangeText: (text: string) => setTyped((now) => ({ ...now, [part]: text })),
    disabled: change.busy,
  });
  return (
    <>
      <TextField {...entity} {...field("entity")} />
      <TextField {...address} {...field("address")} multiline />
      <TextField {...contact} {...field("contact")} multiline />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveNotice" })}
        send={() => save(typed)}
        change={change}
        cancel={cancel}
      />
    </>
  );
}

function WebsitePanel({
  api,
  page,
  change,
  edit,
  toStart,
}: PartProps & {
  /** Moves focus to the part's heading, once the page is public or not any more. */
  toStart: () => void;
}) {
  const intl = useIntl();
  const { organisations } = api;
  const { announcer } = storesFor(api);
  const { website, verifiedAt } = page;
  // The hub shows a code only to who names the website, so it is kept here.
  const [proof, setProof] = useState<WebsiteCode | null>(null);
  const [checking, setChecking] = useState(false);
  // The form closes also when the website changes, which takes focus to the code.
  const { confirming: naming, ask, cancel, trigger } = useConfirmation(website);

  const name = (wanted: string) =>
    change.run(
      async (): Promise<
        Outcome<Pick<Organisation, "verifiedAt" | "pageRemoved" | "pageDown"> & WebsiteCode>
      > => {
        // Naming a website ends the verification of another one. So it may
        // go only over what the person saw, not over what another owner did
        // since the page was read.
        const read = await organisations.read(page.id);
        if (!read.ok) return read;
        const now = read.value;
        // The hub leaves out the port that `https` has anyway.
        const same = now.website === wanted.replace(/:443$/, "");
        if (
          !same &&
          (now.website !== website || (now.verifiedAt === null) !== (verifiedAt === null))
        ) {
          return { ok: false, problem: { kind: "organisation", code: "website_changed" } };
        }
        const named = await organisations.setWebsite(page.id, wanted);
        return named.ok
          ? {
              ok: true,
              value: {
                ...named.value,
                verifiedAt: same ? now.verifiedAt : null,
                pageRemoved: now.pageRemoved,
                pageDown: now.pageRemoved || (same && now.pageDown),
              },
            }
          : named;
      },
      (named) => {
        setProof(named);
        edit((current) => ({
          ...current,
          website: named.website,
          verifiedAt: named.verifiedAt,
          pageRemoved: named.pageRemoved,
          pageDown: named.pageDown,
        }));
        if (named.website === website) cancel();
      },
    );
  const check = () =>
    change.run(
      async () => {
        setChecking(true);
        const answer = await organisations.checkWebsite(page.id);
        setChecking(false);
        return answer;
      },
      (checked) => {
        edit(() => checked);
        if (!isPublic(checked)) return;
        toStart();
        announcer.say("organisation.nowPublic");
      },
    );
  return (
    <Panel gap="lg" testID="organisation-website">
      <Text variant="title" level={3}>
        {intl.formatMessage({ id: "organisation.website" })}
      </Text>
      {website !== null && <Text selectable>{website}</Text>}
      <Text tone="muted">
        {verifiedAt === null
          ? intl.formatMessage({ id: "organisation.websiteWhat" })
          : intl.formatMessage(
              { id: "organisation.websiteVerified" },
              { date: intl.formatDate(new Date(verifiedAt * 1000), { dateStyle: "long" }) },
            )}
      </Text>
      {naming ? (
        <WebsiteForm
          shown={isPublic(page)}
          change={change}
          send={(wanted) => void name(wanted)}
          cancel={cancel}
        />
      ) : (
        <PillButton
          ref={trigger}
          label={intl.formatMessage({
            id: website === null ? "organisation.nameWebsite" : "organisation.changeWebsite",
          })}
          onPress={ask}
          disabled={change.busy}
        />
      )}
      {website !== null && verifiedAt !== null && (
        <Text>{intl.formatMessage({ id: "organisation.codeStays" })}</Text>
      )}
      {isPublic(page) && <TakeOff {...{ api, page, change, edit, toStart }} />}
      {website !== null &&
        (proof?.website === website ? (
          <CodePlaces key={proof.code} proof={proof} />
        ) : (
          <PillButton
            label={intl.formatMessage({ id: "organisation.showCode" })}
            onPress={() => void name(website)}
            disabled={change.busy}
          />
        ))}
      {website !== null && verifiedAt === null && (
        <>
          {page.legalNotice === null ? (
            <Text>{intl.formatMessage({ id: "organisations.error.noticeMissing" })}</Text>
          ) : (
            <>
              {!page.pageRemoved && (
                <Text>{intl.formatMessage({ id: "organisation.checkMeans" })}</Text>
              )}
              <PillButton
                label={intl.formatMessage({
                  id: checking ? "organisation.checking" : "organisation.check",
                })}
                onPress={() => void check()}
                disabled={change.busy}
              />
            </>
          )}
        </>
      )}
    </Panel>
  );
}

/**
 * Takes the page off the public, once the owner read what stops with it: what
 * stops when the code was gone for two weeks, since the hub knows one state.
 */
function TakeOff({ api, page, change, edit, toStart }: PartProps & { toStart: () => void }) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const label = intl.formatMessage({ id: "organisation.takeOff" });
  if (!confirming)
    return <PillButton ref={trigger} label={label} onPress={ask} disabled={change.busy} />;
  const say = (always: MessageId, voice: readonly MessageId[], work: MessageId) =>
    [always, ...(VOICES_OFFERED ? voice : []), ...(COLLABORATIONS_OFFERED ? [work] : [])]
      .map((id) => intl.formatMessage({ id }, { name: isolate(page.name) }))
      .join("\n\n");
  return (
    <Confirm
      // What nobody can undo stands here, and what comes back with the page under it.
      question={say(
        "organisation.takeOffConfirm",
        ["organisation.takeOffEnds"],
        "organisation.takeOffWorkEnds",
      )}
      more={{
        label: intl.formatMessage({ id: "common.moreAbout" }),
        text: say(
          "organisation.takeOffWebsite",
          ["organisation.takeOffVoice", "organisation.takeOffSupport"],
          "organisation.takeOffWork",
        ),
      }}
      confirmLabel={label}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={() =>
        void change.run(
          () => api.organisations.endVerification(page.id),
          (changed) => {
            edit(() => changed);
            toStart();
            storesFor(api).announcer.say("organisation.takenOff");
          },
        )
      }
      onCancel={cancel}
      busy={change.busy}
      inScroll
    />
  );
}

function WebsiteForm({
  shown,
  change,
  send,
  cancel,
}: {
  shown: boolean;
  change: Change;
  send: (website: string) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useEntered(change, "");
  useFormGuard(typed !== "");
  const { ref, ...field } = useRefusedField(change, ["invalid_website"]);
  useEffect(() => {
    if (!shown) focus(ref.current);
  }, [shown, ref]);
  return (
    <>
      {shown && <Warning testID="website-warning" id="organisation.websiteTakesDown" />}
      <TextField
        {...field}
        ref={ref}
        testID="website-address"
        label={intl.formatMessage({ id: "organisation.websiteAddress" })}
        hint={intl.formatMessage({ id: "organisation.websiteHint" })}
        value={typed}
        onChangeText={setTyped}
        inputMode="url"
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        autoComplete="off"
        disabled={change.busy}
      />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.nameWebsite" })}
        send={() => send(typed)}
        change={change}
        cancel={cancel}
      />
    </>
  );
}
