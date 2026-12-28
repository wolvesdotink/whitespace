import { useCallback } from "react";
import { managesPage } from "../members/api";
import { CreateScreen } from "../members/CreateScreen";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { ManagersOnly } from "./ManagersOnly";
import { projectHref } from "./routes";

const WORDS = {
  title: "newProject.title",
  intro: "newProject.intro",
  create: "newProject.create",
  lost: "newProject.lost",
} as const;

/** The form that makes a project, which the account owns, or `organisation`, for which it acts. */
export function NewProjectScreen({
  api,
  organisation = null,
}: {
  api: AccountApi;
  organisation?: string | null;
}) {
  return organisation === null ? (
    <CreateScreen
      api={api}
      requests={api.projects}
      kind="project"
      words={WORDS}
      list={storesFor(api).projects.own}
      hrefOf={projectHref}
    />
  ) : (
    <ForOrganisation api={api} organisation={organisation} />
  );
}

/** Reads the organisation first: whether the account may do this for it, and its name, for the form to say. */
function ForOrganisation({ api, organisation }: { api: AccountApi; organisation: string }) {
  const back = `/organisation-projects/${organisation}` as const;
  const read = useCallback(() => api.organisations.read(organisation), [api, organisation]);
  const leave = useLeave(back);
  return (
    <Opening testID="new-project" back={leave} read={read} loading="organisation.loading">
      {({ name, role }) =>
        !managesPage({ role }) ? (
          <ManagersOnly testID="new-project" name={name} back={leave} />
        ) : (
          <CreateScreen
            api={api}
            requests={api.projectsOf(organisation)}
            kind="project"
            words={{ ...WORDS, intro: "newProject.introFor" }}
            owner={name}
            list={storesFor(api).projects.of(organisation)}
            hrefOf={(id) => projectHref(id, organisation)}
            back={back}
          />
        )
      }
    </Opening>
  );
}
