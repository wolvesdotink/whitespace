// Where an own post shows, and changing it. The hub puts no post on a page
// yet (steps 16 and 18 of docs/decisions/0007-organisation-voice.md) and has
// no list that says where a post stands, so that list stands in for the hub's.
// The post, the project and the refusals are real.

import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openApp,
  openComposer,
  ownPost,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ pages: true });

test("an author writes a post, puts it into a private project, after reading who sees it there, and takes it out @desktop", async ({
  page,
  shoot,
}) => {
  test.slow();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const inspect = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  await signedInAccount(page, newProfile("Ada Author"));
  await openApp(page, "/new-project");
  await page.getByTestId("project-name").fill("Night Shift");
  await button(text("newProject.create")).click();
  await expect(page.getByTestId("project-note")).toBeVisible();

  const shift = { name: isolated("Night Shift") };
  const members = `${text("places.members", shift)} ${text("places.whenPublic", shift)}`;
  // The page of the new project stands above the tabs.
  await openApp(page);
  await openComposer(page);
  await page.getByTestId("compose-text").fill("The last night, from ten to six.");
  await button(text("places.changeProject")).click();
  await button("Night Shift").click();
  await expect(page.getByTestId("meaning-project")).toHaveText(members);
  await inspect("a new post for a private project");
  // The hub publishes nothing of it, rather than for everyone.
  await button(text("compose.post")).click();
  await expect(page.getByTestId("compose-status")).toHaveText(text("compose.error.noMember"));
  const phone = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 422 });
  await inspect("a new post whose project the hub refuses");
  if (phone !== null) await page.setViewportSize(phone);
  await button(text("places.changeProject")).click();
  await button(text("places.none")).click();
  await button(text("compose.post")).click();
  await expect(ownPost(page, "The last night, from ten to six.")).toBeVisible();

  const listed = page.waitForResponse(/\/posts\/by-account\//);
  await openApp(page, "/profile");
  const own: { posts: object[] } = await (await listed).json();
  let places: object = { on_timeline: true };
  await page.route("**/posts/own", (route) =>
    route.fulfill({ json: { ...own, posts: own.posts.map((post) => ({ ...post, ...places })) } }),
  );

  await openApp(page, "/profile");
  await button(text("postMenu.label")).click();
  await page.getByRole("link", { name: text("places.title"), exact: true }).click();
  await expect(button(text("places.save"))).toBeDisabled();
  await button(text("places.changeProject")).click();
  await button("Night Shift").click();
  await expect(page.getByTestId("meaning-project")).toHaveText(members);
  await expect(button(text("places.changeProject"))).toBeFocused();
  await inspect("a project chosen for a post");

  await button(text("places.save")).click();
  await expect(page.getByTestId("change-failed")).toHaveText(text("places.error.member"));
  await expect(page.getByTestId("change-failed")).toBeFocused();
  await inspect("a page that the hub refuses for a post");
  // The form went back to where the post stands.
  await button(text("places.changeProject")).click();
  await button("Night Shift").click();

  await page.route("**/posts/*/pages", (route) => {
    places = route.request().postDataJSON();
    return route.fulfill({ status: 204 });
  });
  await button(text("places.save")).click();
  await expectAnnounced(page, "announcements", text("places.saved"));
  await expect(page.getByTestId("post-places")).toBeVisible();
  await inspect("own post in a project");

  await button(text("postMenu.label")).click();
  await page.getByRole("link", { name: text("places.title"), exact: true }).click();
  await button(text("places.changeProject")).click();
  await button(text("places.none")).click();
  await expect(page.getByTestId("becomes-public")).toHaveText(text("places.after.members", shift));
  const size = page.viewportSize();
  await page.setViewportSize({ width: 195, height: 422 });
  await inspect("a post that leaves a private project");
  if (size !== null) await page.setViewportSize(size);

  await openApp(page, "/your-projects");
  await page.getByRole("link", { name: /Night Shift/ }).click();
  await page.getByRole("link", { name: text("projectPosts.title"), exact: true }).click();
  await button(text("postMenu.label")).click();
  await button(text("projectPosts.takeOut")).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspect("asked to take a post out of a project");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("projectPosts.takeOut") })
    .click();
  await expectAnnounced(page, "announcements", text("projectPosts.takenOut"));
  await expect(page.getByText(text("projectPosts.none"))).toBeVisible();
  expect(places).toEqual({ organisation: null, project: null, on_timeline: false });
});
