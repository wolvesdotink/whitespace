import { MemberScreen } from "../members/MemberScreen";
import { VOICES_OFFERED } from "../members/offered";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { ifDecides } from "../voice/decides";
import { VoicePart } from "../voice/VoicePart";
import { isPublic, type Organisation, type OrganisationEntry, type Role } from "./api";
import { PublicPart } from "./PublicPart";
import { invites, offers, ROLE_WORDS } from "./roles";

const WORDS = {
  loading: "organisation.loading",
  gone: "organisations.error.gone",
  left: "organisation.left",
} as const;

/** One organisation as its members see it. An owner may leave while there is another, and delete it. */
export function OrganisationScreen({ api, id }: { api: AccountApi; id: string }) {
  return (
    <MemberScreen<Role, OrganisationEntry, Organisation>
      api={api}
      id={id}
      kind="organisation"
      requests={api.organisations}
      entries={storesFor(api).organisations}
      words={WORDS}
      roles={ROLE_WORDS}
      invites={invites}
      offers={offers}
      note={(page, intl) =>
        isPublic(page) ? null : intl.formatMessage({ id: "organisation.private" })
      }
      editable={(page) =>
        page.role !== "owner"
          ? null
          : isPublic(page)
            ? "organisation.wordsShow"
            : "organisation.wordsShowMembers"
      }
      part={(page, change, edit) => (
        <>
          <PublicPart api={api} page={page} change={change} edit={edit} />
          {VOICES_OFFERED && page.role !== "member" && (
            <VoicePart api={api} page={page} change={change} />
          )}
        </>
      )}
      givesUp={(role) =>
        ifDecides(api, role === "member" ? "voice.leaveDecides" : "voice.stepDownDecides", id)
      }
      actions={({ role }, { leave, end }) => [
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
                question: "organisation.deleteConfirm",
                typeName: true,
                act: () => end(() => api.organisations.delete(id), "organisation.deleted"),
              } as const,
            ]
          : []),
      ]}
    />
  );
}
