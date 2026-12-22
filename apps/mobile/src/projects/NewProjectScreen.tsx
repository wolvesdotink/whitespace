import { CreateScreen } from "../members/CreateScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { projectHref } from "./routes";

const WORDS = {
  title: "newProject.title",
  intro: "newProject.intro",
  create: "newProject.create",
  lost: "newProject.lost",
} as const;

/** The form that makes a project. */
export function NewProjectScreen({ api }: { api: AccountApi }) {
  return (
    <CreateScreen
      api={api}
      requests={api.projects}
      kind="project"
      words={WORDS}
      list={storesFor(api).projects}
      hrefOf={projectHref}
    />
  );
}
