// What the owner of an organisation does with its projects, against the real
// hub: they make one in its name, find another organisation by its name and
// invite it, post in its voice for the members, move that post to the page of
// the organisation and delete it, announce the project and call that off, hand
// it over, and take the page of the organisation off the public.

import { randomBytes } from "node:crypto";
import { loadCrypto } from "@whitespace/crypto";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { createOrganisation, ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({
  pages: true,
  hubEnv: {
    WS_TEST_HUB_PAID_WORK: "yes",
    WS_TEST_HUB_PROVES_WEBSITES: "yes",
    WS_TEST_HUB_VOICES: "yes",
  },
});

const NORTH = "Studio North";
const HARBOUR = "Harbour Museum of the Supercalifragilistic Sea";

test("an owner makes a project for their organisation, invites another one and hands it over", async ({
  page,
  shoot,
  stack,
}) => {
  test.slow();
  await signedInAccount(page, newProfile("Vera Viewer"));
  const { client } = await ownAuthor(page, await loadCrypto(), stack);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  // A hub counts a website as proven for one organisation alone.
  const tag = randomBytes(4).toString("hex");
  /** An organisation of the person with a public page and a voice, without which none can be invited. */
  const organisation = async (name: string, website: string) => {
    const id = await createOrganisation(client, {
      ...{ name, description: "", website },
      legal_notice: { entity: name, address: "1 Quay Road", contact: "mail@harbour.example" },
    });
    await openApp(page, `/organisation/${id}`);
    await button(text("voice.setUp")).click();
    await expect(page.getByTestId("voice")).toContainText(
      text("voice.can", { name: isolated(name) }),
    );
    return id;
  };
  const north = await organisation(NORTH, `https://north-${tag}.example`);
  const website = `https://harbour-${tag}.example`;
  const harbour = await organisation(HARBOUR, website);

  const answer = (name: string) =>
    page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
  const inspect = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  /** Looks at a screen as wide as a phone, and as wide as one with the text at 200 %. */
  const inspectBoth = async (name: string) => {
    await inspect(name);
    const size = page.viewportSize();
    await page.setViewportSize({ width: 195, height: 422 });
    await inspect(`${name} at 195 pixels`);
    if (size !== null) await page.setViewportSize(size);
  };

  await openApp(page, `/organisation-projects/${north}`);
  await expect(page.getByText(text("projects.voice.empty"))).toBeVisible();
  await page.getByRole("link", { name: text("newProject.title"), exact: true }).click();
  await expect(
    page.getByText(text("newProject.introFor", { owner: isolated(NORTH) })),
  ).toBeVisible();
  await inspectBoth("new project of an organisation");
  await page.getByTestId("project-name").fill("Night Shift");
  await button(text("newProject.create")).click();
  const standing = (role: "owner" | "admin") =>
    page.getByText(
      text("projects.acting.role", {
        organisation: isolated(NORTH),
        role: text(`projects.role.${role}`),
      }),
      { exact: true },
    );
  await expect(standing("owner")).toBeVisible();
  const project = new URL(page.url()).pathname.split("/").at(-1) ?? "";

  await button(text("organisation.invite")).click();
  await expect(button(text("projects.invite.person"))).toBeFocused();
  await button(text("projects.invite.organisation")).click();
  await page.getByTestId("invite-organisation").fill("Harbour Museum");
  await page.getByTestId("invite-organisation").press("Enter");
  const found = button(
    text("projects.invite.chooseName", { name: isolated(HARBOUR), website: isolated(website) }),
  );
  await expect(found).toBeVisible();
  await expect(button(text("organisation.sendInvitation"))).toBeDisabled();
  await inspectBoth("organisations found to invite");
  await found.click();
  await expect(page.getByTestId("invite-chosen")).toBeFocused();
  await inspectBoth("organisation chosen to invite");
  await button(text("organisation.sendInvitation")).click();
  await expect(page.getByTestId("sent-invitation")).toContainText(text("projects.invite.answers"));

  await openApp(page, `/organisation-projects/${harbour}`);
  await expect(page.getByTestId("invitation")).toContainText(
    text("projects.voice.invitedFor", { organisation: isolated(HARBOUR) }),
  );
  await inspectBoth("invitation for an organisation");
  await button(text("organisations.acceptName", { name: isolated("Night Shift") })).click();
  await expectAnnounced(
    page,
    "announcements",
    text("projects.voice.joined", { name: isolated("Night Shift") }),
  );

  // A post in its voice for the members of the project, which its page does not hold.
  await openApp(page, "/create");
  await page.getByTestId("compose-text").fill("Six in the morning. The paint is dry.");
  await button(text("compose.changeVoice")).click();
  await button(NORTH).click();
  await button(text("places.changeProject")).click();
  await button("Night Shift").click();
  await expect(page.getByTestId("meaning-project")).toContainText(
    text("places.voice.members", {
      name: isolated("Night Shift"),
      organisation: isolated(NORTH),
    }),
  );
  await inspectBoth("post of an organisation for the members of a project");
  await button(text("compose.postAs", { name: isolated(NORTH) })).click();
  await expect(page).toHaveURL(new RegExp(`/members-posts/${project}\\?organisation=${north}`));
  await expect(page.getByText("Six in the morning. The paint is dry.")).toBeVisible();
  await openApp(page, `/organisation-page/${north}`);
  await expect(page.getByRole("heading", { name: NORTH, exact: true })).toBeVisible();
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();
  // Its members still find the post, and an owner can move it or delete it.
  await openApp(page, `/organisation-posts/${north}`);
  await expect(page.getByTestId("post-places")).toContainText(text("places.membersOnly"));
  await button(text("postMenu.label")).click();
  await page.getByRole("link", { name: text("places.title"), exact: true }).click();
  await button(text("places.changeProject")).click();
  await button(text("places.none")).click();
  const onPage = text("places.voice.profile", { name: isolated(NORTH) });
  await page.getByRole("checkbox", { name: onPage }).click();
  await expect(page.getByTestId("becomes-public")).toContainText(
    text("places.after.members", { name: isolated("Night Shift") }),
  );
  await inspectBoth("where a post of an organisation shows");
  await button(text("places.save")).click();
  await expectAnnounced(page, "announcements", text("places.saved"));
  await expect(page.getByTestId("post-places")).toHaveCount(0);
  await button(text("postMenu.label")).click();
  await button(text("postMenu.delete")).click();
  await answer(text("postMenu.delete"));
  await expect(page.getByText(text("voicePosts.none"))).toBeVisible();

  await openApp(page, `/project/${project}?organisation=${north}`);
  await button(text("project.announce")).click();
  await answer(text("project.announce"));
  await expect(page.getByTestId("project-note")).toBeFocused();
  await inspectBoth("announced project of an organisation");
  await button(text("project.callOff")).click();
  await answer(text("project.callOff"));
  await expect(button(text("project.announce"))).toBeVisible();

  const named = { name: isolated(HARBOUR) };
  await button(text("organisation.memberMenu", named)).click();
  await button(text("projects.role.owner")).click();
  await inspectBoth("asked to hand a project of an organisation over");
  await answer(text("project.handOver"));
  await expectAnnounced(page, "announcements", text("projects.acting.handedOver", named));
  await expect(standing("admin")).toBeVisible();
  await expect(button(text("project.archive"))).toHaveCount(0);

  await openApp(page, `/organisation/${north}`);
  await button(text("organisation.takeOff")).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspectBoth("asked to take a page off the public");
  await answer(text("organisation.takeOff"));
  await expectAnnounced(page, "announcements", text("organisation.takenOff"));
  await expect(button(text("organisation.takeOff"))).toHaveCount(0);
});
