import { redirectSystemPath } from "../app/+native-intent";

const WEB = "https://app.example.org";
const POST = `01${"a".repeat(64)}`;

beforeEach(() => Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: WEB }));

it.each([
  [`${WEB}/u/anna`, "/u/anna"],
  [`${WEB}/u/@anna?account=${"b".repeat(32)}`, `/u/@anna?account=${"b".repeat(32)}`],
  [`${WEB}/post-comments/${POST}`, `/post-comments/${POST}`],
  [`${WEB}/organisation-page/${"c".repeat(32)}`, `/organisation-page/${"c".repeat(32)}`],
  [`${WEB}/project-page/${"c".repeat(32)}`, `/project-page/${"c".repeat(32)}`],
  [
    `${WEB}/account-stories/${"c".repeat(32)}?story=${POST}`,
    `/account-stories/${"c".repeat(32)}?story=${POST}`,
  ],
  [`${WEB}/u/../delete-account`, null],
  [`${WEB}/u/%2e%2e/export-data`, null],
  [`${WEB}/u/a%2F..%2F..%2Frecovery-phrase`, null],
  [`${WEB}/u/a/b`, null],
  [`${WEB}/u/`, null],
  [`${WEB}/delete-account`, null],
  ["https://other.example.org/u/anna", null],
  ["whitespace:///u/anna", null],
  ["whitespace://delete-account", null],
  ["", null],
])("opens of %s only a page that people send each other", (path, page) => {
  expect(redirectSystemPath({ path, initial: false })).toBe(page);
  expect(redirectSystemPath({ path, initial: true })).toBe(page ?? "/");
});
