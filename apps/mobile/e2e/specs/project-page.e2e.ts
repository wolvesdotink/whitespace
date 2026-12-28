// How a project goes public, and what a stranger then reads. No hub makes a
// project public yet (step 16 of docs/decisions/0007-organisation-voice.md),
// so past its refusals the answers that depend on it stand in for the hub's.
// The posts on the page are real ones, of the owner's own page.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openApp,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ pages: true });

const NAME = "Night Shift";
const PUBLIC_AT = 1_800_000_000;
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

/** A project the account of `page` just made, as the hub answers for it, and who its members are. */
async function newProject(page: Page) {
  await openApp(page, "/new-project");
  await page.getByTestId("project-name").fill(NAME);
  await page.getByTestId("project-description").fill("A film shot between dusk and dawn.");
  const listed = page.waitForResponse((answer) => /\/projects\/\w+\/members$/.test(answer.url()));
  const read = page.waitForResponse((answer) => /\/projects\/[0-9a-f]{32}$/.test(answer.url()));
  await button(page, text("newProject.create")).click();
  const project: { id: string } & Record<string, unknown> = await (await read).json();
  const members: { members: { account: string }[] } = await (await listed).json();
  return { project, members };
}

test("a stranger reads the page of a public project, sees who is in it, and follows it", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  await writePost(ada.page, "The last night, from ten to six.");
  const { project, members } = await newProject(ada.page);
  const address = `/project-page/${project.id}`;

  await openApp(page, address);
  await expect(page.getByTestId("project-page-missing")).toHaveText(text("projectPage.missing"));
  await inspect("no public page of a project");

  const { role, ...seen } = project;
  await page.route(`**/projects/${project.id}`, (route) =>
    route.fulfill({ json: { ...seen, is_private: false, public_at: PUBLIC_AT } }),
  );
  await page.route(`**/projects/${project.id}/members`, (route) =>
    route.fulfill({ json: members }),
  );
  await page.route(`**/posts/by-account/${project.id}`, (route) =>
    route.continue({
      url: route
        .request()
        .url()
        .replace(project.id, members.members[0]?.account ?? ""),
    }),
  );
  await openApp(page, address);
  await expect(page.getByRole("heading", { name: NAME, exact: true })).toBeVisible();
  await expect(page.getByTestId("project-owner")).toHaveText(
    text("projectPage.owner", { name: isolated("Ada Author") }),
  );
  await expect(page.getByText("The last night, from ten to six.")).toBeVisible();
  await inspect("page of a project");

  await button(page, text("projectPage.showMembers")).click();
  await expect(page.getByTestId("member")).toContainText("Ada Author");
  await inspect("members on the page of a project");

  // The hub's own refusal, as after a removal while the page was open.
  await button(page, text("follow.follow")).click();
  await expect(page.getByText(text("follow.pageGone"))).toBeVisible();
  await inspect("follow refused");
  await page.route(`**/social/following/${project.id}`, (route) =>
    route.fulfill({ status: 201, json: { account: project.id, following: true } }),
  );
  await button(page, text("follow.follow")).click();
  await expect(button(page, text("follow.unfollow"))).toBeVisible();
  await expectAnnounced(page, "announcements", text("follow.youFollow", { name: isolated(NAME) }));
});

test("an owner announces that a project goes public, reads until when, and calls it off", async ({
  page,
  shoot,
}) => {
  test.slow();
  const inspect = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  const answer = (name: string) =>
    page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
  const named = { name: isolated(NAME) };
  const note = page.getByTestId("project-note");
  await signedInAccount(page, newProfile("Vera Viewer"));
  const { project } = await newProject(page);
  const announce = text("project.announce");

  // The hub refuses it, and nothing changes.
  await button(page, announce).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspect("question before a project goes public");
  await answer(announce);
  await expect(page.getByTestId("change-failed")).toHaveText(text("projects.error.closed"));
  await expect(note).toHaveText(text("project.private"));

  const publication = `**/projects/${project.id}/publication`;
  await page.route(publication, (route) =>
    route.fulfill({ json: { ...project, public_at: PUBLIC_AT } }),
  );
  await button(page, announce).click();
  await answer(announce);
  await expect(note).toHaveText(
    `${text("project.announced", { date: new Date(PUBLIC_AT * 1000) })} ${text("project.announcedPosts")}`,
  );
  await expect(note).toBeFocused();
  await expectAnnounced(page, "announcements", text("project.announcedNow", named));
  await inspect("announced project");

  // The hub's own answer again.
  await page.unroute(publication);
  await button(page, text("project.callOff")).click();
  await answer(text("project.callOff"));
  await expect(note).toHaveText(text("project.private"));
  await expect(note).toBeFocused();

  await page.route(`**/projects/${project.id}`, (route) =>
    route.fulfill({ json: { ...project, is_private: false, public_at: PUBLIC_AT } }),
  );
  await openApp(page, `/project/${project.id}`);
  await expect(page.getByTestId("page-followers")).toHaveText(
    text("organisation.followers", { count: 0 }),
  );
  await inspect("public project as its owner sees it");
  await page.getByRole("link", { name: text("organisation.seePublicPage"), exact: true }).click();
  await expect(page.getByTestId("project-owner")).toBeVisible();
});

test("an owner names a colleague to act for the organisation in a project, who finds it and stops", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const north = isolated("Studio North");
  const ada = isolated("Ada Author");
  await signedInAccount(page, newProfile("Vera Viewer"));
  const colleague = await secondAccount(newContext, newProfile("Ada Author"));
  const { project } = await newProject(page);
  await openApp(page, "/new-organisation");
  await page.getByTestId("organisation-name").fill("Studio North");
  await button(page, text("newOrganisation.create")).click();
  await expect(page.getByTestId("member")).toBeVisible();
  const organisation = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  await button(page, text("organisation.invite")).click();
  await page.getByTestId("invite-handle").fill(`@${colleague.profile.handle}`);
  await button(page, text("organisation.sendInvitation")).click();
  await expect(page.getByTestId("sent-invitation")).toBeVisible();
  await openApp(colleague.page, "/your-organisations");
  await button(colleague.page, text("organisations.acceptName", { name: north })).click();
  await expect(colleague.page.getByTestId("invitation")).toHaveCount(0);

  // Only an organisation whose website the hub checked joins a project, so
  // what the hub says of this one there is the spec's own.
  let named: string[] = [];
  const member = { account: organisation, kind: "organisation", role: "admin", joined_at: 1 };
  const entry = { id: project.id, name: NAME, organisation, role: "admin", archived_at: null };
  for (const on of [page, colleague.page]) {
    await on.route(
      (url) => url.pathname.includes("/projects/") && !url.pathname.includes("/posts/"),
      (route) => {
        const url = new URL(route.request().url());
        const method = route.request().method();
        const [, rest = ""] = url.pathname.split("/projects/");
        const [id, part, person] = rest.split("/");
        if (method === "OPTIONS") return route.continue();
        if (id === "named")
          return route.fulfill({
            json: { projects: named.length > 0 ? [entry] : [], next_cursor: null },
          });
        if (id !== project.id || url.searchParams.get("organisation") !== organisation)
          return route.continue();
        if (part === "named" && person !== undefined) {
          named = method === "PUT" ? [person] : [];
          return route.fulfill({ status: 204 });
        }
        const answers: Record<string, unknown> = {
          named: { people: named },
          members: { members: [member], next_cursor: null },
          invitations: { invitations: [], next_cursor: null },
        };
        return route.fulfill({
          json: part === undefined ? { ...project, role: "admin" } : answers[part],
        });
      },
    );
  }
  const address = `/project/${project.id}?organisation=${organisation}`;
  await openApp(page, address);
  await expect(page.getByTestId("colleague")).toHaveCount(2);
  await inspect(page, "project in the name of an organisation");
  await button(page, text("projects.named.addName", { name: ada })).click();
  await expectAnnounced(
    page,
    "announcements",
    text("projects.named.added", { name: ada, of: north }),
  );
  await expect(button(page, text("projects.named.takeBackName", { name: ada }))).toBeVisible();

  await openApp(colleague.page, "/your-projects");
  await expect(colleague.page.getByTestId("acting-project")).toContainText("Studio North");
  await inspect(colleague.page, "projects of whoever was named");
  await colleague.page.getByTestId("acting-project").getByRole("link").click();
  await expect(colleague.page.getByTestId("member")).toBeVisible();
  await expect(colleague.page.getByTestId("colleague")).toHaveCount(0);
  await openApp(colleague.page, "/your-projects");
  const own = { name: isolated(NAME) };
  await button(colleague.page, text("projects.acting.stopName", own)).click();
  await expect(colleague.page.getByTestId("confirm-question")).toBeFocused();
  await button(colleague.page, text("projects.acting.stop")).click();
  await expectAnnounced(colleague.page, "announcements", text("projects.acting.stopped", own));
  await expect(colleague.page.getByTestId("acting-projects-empty")).toBeVisible();
});
