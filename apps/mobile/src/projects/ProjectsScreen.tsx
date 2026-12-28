import { useIntl } from "react-intl";
import { MembershipsScreen } from "../members/MembershipsScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { NamedProjects } from "./NamedProjects";
import { ROLE_WORDS } from "./roles";
import { NEW_PROJECT_PATH, projectHref } from "./routes";

const WORDS = {
  title: "projects.title",
  loading: "projects.loading",
  empty: "projects.what",
  rule: "organisations.rule",
  more: "projects.more",
  loadingMore: "projects.loadingMore",
  open: "projects.open",
  create: "newProject.title",
} as const;

/**
 * The projects the account is a member of, the invitations to others, and
 * those in which it acts for an organisation.
 */
export function ProjectsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  return (
    <MembershipsScreen
      api={api}
      requests={api.projects}
      list={storesFor(api).projects.own}
      testID="projects"
      words={WORDS}
      roles={ROLE_WORDS}
      standing={({ role, archived }) =>
        intl.formatMessage(
          { id: archived ? "projects.ownRoleArchived" : "organisations.ownRole" },
          { role: ROLE_WORDS.name(role, intl) },
        )
      }
      hrefOf={projectHref}
      createHref={NEW_PROJECT_PATH}
    >
      <NamedProjects api={api} />
    </MembershipsScreen>
  );
}
