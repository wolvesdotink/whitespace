import { useState } from "react";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { isolate } from "../i18n/isolate";
import { type EntryLists, managesPage } from "../members/api";
import { MemberScreen } from "../members/MemberScreen";
import { VOICES_OFFERED } from "../members/offered";
import { MESSAGES_OFFERED } from "../messages/offered";
import { OrganisationMoney } from "../money/ReceiveScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { HeldNotice } from "../statements/HeldNotice";
import { ifDecides } from "../voice/decides";
import { VoicePart } from "../voice/VoicePart";
import { isPublic, type Organisation, type OrganisationEntry, type Role } from "./api";
import { PublicPart } from "./PublicPart";
import { invites, offers, ROLE_WORDS } from "./roles";
import { SharedDraftsPart } from "./SharedDraftsScreen";

const WORDS = {
  loading: "organisation.loading",
  gone: "organisations.error.gone",
  left: "organisation.left",
} as const;

/**
 * One organisation as its members see it. Each of them can hide that they
 * are one. An owner may leave while there is another, and delete it.
 */
export function OrganisationScreen({ api, id }: { api: AccountApi; id: string }) {
  const { organisations, projects, announcer } = storesFor(api);
  const [lists] = useState(
    (): EntryLists<Role, OrganisationEntry> => ({
      saw: (_, now) => {
        organisations.update(now.id, () => now);
        projects.changed();
      },
      member: (page, account, role) => {
        if (account !== api.account) return;
        projects.changed();
        if (role === null) organisations.filter((entry) => entry.id !== page);
        else organisations.update(page, (entry) => ({ ...entry, role }));
      },
    }),
  );
  return (
    <MemberScreen<Role, OrganisationEntry, Organisation>
      api={api}
      id={id}
      kind="organisation"
      requests={api.organisations}
      lists={lists}
      words={WORDS}
      roles={ROLE_WORDS}
      invites={invites}
      inviteNote={(page) => (page.hidden ? "organisation.inviteTells" : null)}
      offers={offers}
      note={(page, intl) =>
        [
          ...(isPublic(page) ? [] : ["organisation.private" as const]),
          page.hidden
            ? ("organisation.hidden" as const)
            : isPublic(page)
              ? ("organisation.shown" as const)
              : ("organisation.willShow" as const),
          ...(page.hidden && COLLABORATIONS_OFFERED
            ? ["organisation.hiddenInRequests" as const]
            : []),
        ]
          .map((id) => intl.formatMessage({ id }))
          .join(" ")
      }
      pictured={managesPage}
      editable={(page) =>
        !managesPage(page)
          ? null
          : isPublic(page)
            ? "organisation.wordsShow"
            : "organisation.wordsShowMembers"
      }
      part={(page, change, edit) => (
        <>
          {VOICES_OFFERED && page.role !== "member" && <HeldNotice api={api} organisation={page} />}
          <PublicPart api={api} page={page} change={change} edit={edit} />
          {VOICES_OFFERED && page.role !== "member" && (
            <VoicePart api={api} page={page} change={change} />
          )}
          {VOICES_OFFERED && <SharedDraftsPart id={page.id} />}
          {page.role === "owner" && <OrganisationMoney api={api} page={page} />}
        </>
      )}
      givesUp={(role) =>
        ifDecides(api, role === "member" ? "voice.leaveDecides" : "voice.stepDownDecides", id)
      }
      actions={({ role, name, hidden }, { change, leave, end, update, toNote }) => [
        {
          label: hidden ? "organisation.show" : "organisation.hide",
          question: hidden ? "organisation.showConfirm" : "organisation.hideConfirm",
          further: async () =>
            !hidden && COLLABORATIONS_OFFERED && MESSAGES_OFFERED
              ? "organisation.hideThreads"
              : null,
          act: () =>
            change.run(
              () => api.organisations.setHidden(id, !hidden),
              () => {
                update((current) => ({ ...current, hidden: !hidden }));
                toNote();
                announcer.say(hidden ? "organisation.shownNow" : "organisation.hiddenNow", {
                  name: isolate(name),
                });
              },
            ),
        },
        {
          label: "organisation.leave",
          question: "organisation.leaveConfirm",
          further: () => ifDecides(api, "voice.leaveDecides", id),
          act: leave,
        },
        ...(role === "owner"
          ? [
              {
                label: "organisation.delete",
                question: VOICES_OFFERED
                  ? "organisation.deleteVoiceConfirm"
                  : "organisation.deleteConfirm",
                typeName: true,
                act: () => end(() => api.organisations.delete(id), "organisation.deleted"),
              } as const,
            ]
          : []),
      ]}
    />
  );
}
