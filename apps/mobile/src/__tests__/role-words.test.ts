// What the app says a role may do must not promise what the build does not
// offer, nor deny what it does.

import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { ROLES as ORGANISATION } from "../organisations/api";
import { ROLE_WORDS as organisations } from "../organisations/roles";
import { ROLES as PROJECT } from "../projects/api";
import { ROLE_WORDS as projects } from "../projects/roles";

jest.mock("../members/offered", () => ({}));
jest.mock("../collaborations/offered", () => ({}));
const offered = jest.requireMock("../members/offered");
const together = jest.requireMock("../collaborations/offered");

const intl = createIntl({ locale: "en", messages: MESSAGES.en });

it("says of each role what it does in this build", () => {
  const said = (voices: boolean, requests: boolean, open: boolean) => {
    Object.assign(offered, { VOICES_OFFERED: voices, PROJECTS_OFFERED: open });
    together.COLLABORATIONS_OFFERED = requests;
    return [
      ...ORGANISATION.map((role) => organisations.means(role, intl)),
      ...PROJECT.map((role) => projects.means(role, intl)),
    ].map((words) => /publish posts|requests to work|money|own posts/.exec(words)?.[0] ?? "");
  };
  expect(said(false, true, false)).toEqual(["", "", "", "", "", "", ""]);
  expect(said(true, false, false)).toEqual(["own posts", "publish posts", "", "money", "", "", ""]);
  expect(said(true, true, true)[2]).toBe("requests to work");
  expect(said(false, false, true)).toEqual(["", "", "", "", "own posts", "", "money"]);
});
