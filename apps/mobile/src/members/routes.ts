import { ORGANISATIONS_PATH } from "../organisations/routes";
import { PROJECTS_PATH } from "../projects/routes";

export const LIST_PATHS = { organisation: ORGANISATIONS_PATH, project: PROJECTS_PATH } as const;
