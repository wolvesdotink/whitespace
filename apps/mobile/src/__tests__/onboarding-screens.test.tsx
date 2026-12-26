// Each onboarding screen and the profile form on their own, in each state,
// with worst-case content; some cases in both languages and both schemes.

import { fireEvent, render, screen, within } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import { palettes, ThemeProvider } from "@whitespace/ui";
import { renderRouter } from "expo-router/testing-library";
import type { ReactElement, ReactNode } from "react";
import { createIntl, IntlProvider } from "react-intl";
import { AccessibilityInfo, Platform } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { Damaged, Pending, SignedOut, StoreFailed, Welcome } from "../onboarding/OnboardingScreens";
import { SignIn } from "../onboarding/SignIn";
import { ProfileForm } from "../profile/ProfileForm";
import type { AccountApi, OwnProfile, ProfileInput } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { memoryApi } from "../testing/memoryApi";

// The welcome screen reads the operator's terms, which `legal.test.tsx` covers.
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
const RTL_NAME = "נועה ברקת";

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

type Locale = "en" | "de";
type Scheme = "light" | "dark";

const provide = (ui: ReactNode, locale: Locale, scheme: Scheme) => (
  <SafeAreaProvider initialMetrics={PHONE}>
    <IntlProvider locale={locale} messages={MESSAGES[locale]}>
      <ThemeProvider scheme={scheme}>{ui}</ThemeProvider>
    </IntlProvider>
  </SafeAreaProvider>
);
const renderIn = (ui: ReactElement, locale: Locale = "en", scheme: Scheme = "light") =>
  render(provide(ui, locale, scheme));
/** For a step that holds the phone's way back, which only a page can. */
const renderPage = (ui: ReactElement, locale: Locale, scheme: Scheme) =>
  renderRouter({ index: () => provide(ui, locale, scheme) });

const COMBINATIONS = [
  ["en", "light"],
  ["de", "dark"],
] as const;

const noop = () => {};
const signedOut = { busy: false, problem: null, read: jest.fn(), onKept: jest.fn() };

const WORDS = [..."abcdefghijklmnopqrstuvw"].map((letter) => `${letter}word`).concat("zone");

describe.each(COMBINATIONS)("in %s, %s", (locale, scheme) => {
  const m = MESSAGES[locale];

  it("welcomes with the create button at the bottom", async () => {
    const onCreate = jest.fn();
    await renderIn(<Welcome busy={false} problem={null} onCreate={onCreate} />, locale, scheme);
    expect(screen.getByRole("heading", { name: m["welcome.title"] })).toHaveStyle({
      color: palettes[scheme].onPanel,
    });
    await fireEvent.press(screen.getByRole("button", { name: m["welcome.create"] }));
    expect(onCreate).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["unreachable", "problem.unreachable"],
    ["server", "problem.server"],
    ["clock", "problem.clock"],
    ["refused", "problem.refused"],
    ["storage", "problem.storage"],
    ["unexpected", "problem.unexpected"],
  ] as const)("explains a %s problem on the welcome screen", async (kind, id) => {
    await renderIn(<Welcome busy={false} problem={{ kind }} onCreate={noop} />, locale, scheme);
    expect(screen.getByText(m[id])).toBeOnTheScreen();
  });

  it("offers to try again when the store did not answer, and never to create", async () => {
    const onRetry = jest.fn();
    await renderIn(
      <StoreFailed busy={false} problem={{ kind: "storage" }} onRetry={onRetry} />,
      locale,
      scheme,
    );
    expect(screen.getByRole("heading", { name: m["storeFailed.title"] })).toBeOnTheScreen();
    expect(screen.getByText(m["storeFailed.body"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: m["welcome.create"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: m["common.tryAgain"] }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("promises nothing about the profile and posts of an account that may be deleted", () => {
    // The hub's reason can be lost when local storage refuses its write, and
    // then this ordinary question shows for an account the hub deleted.
    const qualified = {
      en: "unless the account was already deleted",
      de: "Sofern das Konto nicht schon gelöscht wurde",
    };
    expect(m["signedOut.confirm"]).toContain(qualified[locale]);
  });
});

describe("once, in English and light", () => {
  const locale: Locale = "en";
  const scheme: Scheme = "light";
  const m = MESSAGES.en;

  it("shows a busy welcome that does not create twice", async () => {
    const onCreate = jest.fn();
    await renderIn(<Welcome busy problem={null} onCreate={onCreate} />, locale, scheme);
    const button = screen.getByRole("button", { name: m["welcome.creating"] });
    expect(button).toBeDisabled();
  });

  it("explains a creation that never reached the hub", async () => {
    await renderIn(
      <Pending
        busy={false}
        attempts={0}
        signIn={false}
        problem={null}
        onResume={noop}
        onDiscard={noop}
      />,
      locale,
      scheme,
    );
    expect(screen.getByText(m["pending.bodyNotSent"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: m["pending.startOver"] }));
    expect(screen.getByText(m["pending.confirmNotSent"])).toBeOnTheScreen();
    // The question takes the place of the buttons, in the action bar.
    expect(screen.queryByRole("button", { name: m["pending.tryAgain"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: m["common.cancel"] }));
    expect(screen.queryByText(m["pending.confirmNotSent"])).toBeNull();
    expect(screen.getByRole("button", { name: m["pending.tryAgain"] })).toBeOnTheScreen();
  });

  it("closes the question to start over when the number of attempts changes", async () => {
    const onDiscard = jest.fn();
    const pending = (attempts: number) => (
      <Pending
        busy={false}
        attempts={attempts}
        signIn={false}
        problem={null}
        onResume={noop}
        onDiscard={onDiscard}
      />
    );
    const view = await renderIn(pending(0), locale, scheme);
    await fireEvent.press(screen.getByRole("button", { name: m["pending.startOver"] }));
    expect(screen.getByText(m["pending.confirmNotSent"])).toBeOnTheScreen();
    // Another tab sent the creation while the question was open.
    await view.rerender(
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale={locale} messages={MESSAGES[locale]}>
          <ThemeProvider scheme={scheme}>{pending(1)}</ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>,
    );
    // The question does not change under the person's finger: it is gone.
    expect(screen.queryByTestId("confirm")).toBeNull();
    expect(screen.queryByRole("button", { name: m["pending.confirmDiscard"] })).toBeNull();
    expect(screen.getByText(m["pending.bodySent"])).toBeOnTheScreen();
    expect(onDiscard).not.toHaveBeenCalled();
    await fireEvent.press(screen.getByRole("button", { name: m["pending.startOver"] }));
    expect(screen.getByText(m["pending.confirmSent"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: m["pending.confirmDiscard"] }));
    expect(onDiscard).toHaveBeenCalledTimes(1);
  });

  it("offers only to start over when the hub refused the creation for good", async () => {
    const onDiscard = jest.fn();
    await renderIn(
      <Pending
        busy={false}
        attempts={1}
        signIn={false}
        problem={{ kind: "creation_refused" }}
        onResume={noop}
        onDiscard={onDiscard}
      />,
      locale,
      scheme,
    );
    expect(screen.getByRole("heading", { name: m["pending.refusedTitle"] })).toBeOnTheScreen();
    expect(screen.getByText(m["problem.creationRefused"])).toBeOnTheScreen();
    // Nothing says that trying again is safe, and nothing offers it.
    expect(screen.queryByText(m["pending.bodySent"])).toBeNull();
    expect(screen.queryByRole("button", { name: m["pending.tryAgain"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: m["pending.startOver"] }));
    await fireEvent.press(screen.getByRole("button", { name: m["pending.confirmDiscard"] }));
    expect(onDiscard).toHaveBeenCalledTimes(1);
  });

  it("shows a creation that is finishing", async () => {
    await renderIn(
      <Pending
        busy
        attempts={2}
        signIn={false}
        problem={{ kind: "unreachable" }}
        onResume={noop}
        onDiscard={noop}
      />,
      locale,
      scheme,
    );
    expect(screen.getByRole("heading", { name: m["pending.busyTitle"] })).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: m["pending.finishing"] })).toBeDisabled();
    // The old problem hides while a new try runs.
    expect(screen.queryByText(m["problem.unreachable"])).toBeNull();
  });

  it("explains a record of another hub", async () => {
    const onRemove = jest.fn();
    await renderIn(
      <Damaged reason="other_hub" busy={false} problem={null} onRemove={onRemove} />,
      locale,
      scheme,
    );
    expect(screen.getByRole("heading", { name: m["damaged.otherHubTitle"] })).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: m["damaged.remove"] }));
    expect(onRemove).not.toHaveBeenCalled();
    await fireEvent.press(screen.getByRole("button", { name: m["damaged.confirmRemove"] }));
    expect(onRemove).toHaveBeenCalledTimes(1);
  });

  it("shows the words on a press only, and takes nothing but the whole phrase back", async () => {
    const read = jest.fn(async () => ({ ok: true as const, value: WORDS }));
    const onKept = jest.fn(async () => null);
    await renderPage(
      <KeepPhrase read={read} onKept={onKept} onLater={noop} askLater />,
      locale,
      scheme,
    );
    expect(screen.getByRole("button", { name: m["recovery.written"] })).toBeDisabled();
    const why = m["recovery.showFirst"].replace("{button}", m["recovery.show"]);
    expect(screen.getByText(why)).toBeOnTheScreen();
    expect(read).not.toHaveBeenCalled();
    await fireEvent.press(screen.getByRole("button", { name: m["recovery.show"] }));
    expect(screen.queryByText(why)).toBeNull();
    expect(within(screen.getByTestId("recovery-words")).getAllByText(/^[a-z]+$/)).toHaveLength(24);
    await fireEvent.press(screen.getByRole("button", { name: m["recovery.written"] }));
    expect(screen.queryByText("zone")).toBeNull();
    const check = async (typed: string) => {
      await fireEvent.changeText(screen.getByTestId("phrase"), typed);
      await fireEvent.press(screen.getByRole("button", { name: m["recovery.finish"] }));
    };
    const wrongAt = (number: number) => m["recovery.checkWrong"].replace("{number}", `${number}`);
    const cases = [
      ["another word", [...WORDS.slice(0, 6), "zoo", ...WORDS.slice(7)], 7],
      ["a missing last word", WORDS.slice(0, 23), 24],
      ["one word too many", [...WORDS, "zone"], 25],
    ] as const;
    for (const [label, words, at] of cases) {
      await check(words.join(" "));
      expect([label, screen.queryByText(wrongAt(at)) !== null]).toEqual([label, true]);
    }
    // The same mistake again is said again.
    jest.mocked(AccessibilityInfo.announceForAccessibility).mockClear();
    await check([...WORDS, "zone"].join(" "));
    expect(AccessibilityInfo.announceForAccessibility).toHaveBeenCalledWith(wrongAt(25));
    expect(onKept).not.toHaveBeenCalled();
    await check(` ${WORDS.join("  ").toUpperCase()}\n`);
    expect(onKept).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["web", "refused", false, true],
    ["web", "has not answered", null, true],
    ["web", "agreed", true, false],
    ["web", "is not known here", undefined, false],
    ["ios", "is no browser", null, false],
  ] as const)("on %s, where the storage %s, says so only if it is at risk", async (...given) => {
    const [os, , storageKept, says] = given;
    const platform = jest.replaceProperty(Platform, "OS", os);
    try {
      const asked = storageKept !== undefined && { storageKept };
      const props = { read: jest.fn(), onKept: jest.fn(), onLater: noop, askLater: true };
      await renderPage(<KeepPhrase {...props} {...asked} />, locale, scheme);
      expect(screen.queryByText(m["recovery.notKept"]) !== null).toBe(says);
    } finally {
      platform.restore();
    }
  });

  it("says what is at risk before it goes on without the words", async () => {
    const onLater = jest.fn();
    await renderPage(
      <KeepPhrase read={jest.fn()} onKept={jest.fn()} onLater={onLater} askLater />,
      locale,
      scheme,
    );
    await fireEvent.press(screen.getByRole("button", { name: m["recovery.later"] }));
    expect(screen.getByText(m["recovery.confirmLater"])).toBeOnTheScreen();
    expect(onLater).not.toHaveBeenCalled();
    await fireEvent.press(screen.getByRole("button", { name: m["recovery.confirmGoOn"] }));
    expect(onLater).toHaveBeenCalledTimes(1);
  });

  it("says what to do about each sign-in that fails, at the words if they are wrong", async () => {
    const problems: Problem[] = [
      { kind: "phrase", fault: { kind: "wrong_word", position: 7 } },
      { kind: "phrase", fault: { kind: "wrong_count" } },
      { kind: "phrase", fault: { kind: "wrong_checksum" } },
      { kind: "sign_in", why: "no_account" },
      { kind: "phrase_replaced", at: Date.UTC(2026, 11, 22, 12) / 1000 },
      { kind: "sign_in", why: "unverified" },
      { kind: "sign_in", why: "deleted" },
      { kind: "unreachable" },
    ];
    let next: Problem | null = null;
    await renderIn(<SignIn onSignIn={async () => next} onBack={noop} />, locale, scheme);
    const phrase = screen.getByTestId("phrase");
    expect(phrase).toHaveProp("autoComplete", "off");
    expect(phrase).toHaveProp("autoCorrect", false);
    expect(phrase).toHaveProp("spellCheck", false);
    await fireEvent.changeText(phrase, "words");
    const said = [];
    for (next of problems) {
      await fireEvent.press(screen.getByRole("button", { name: m["signIn.submit"] }));
      const { id, values } = messageOf(next);
      const text = createIntl({ locale, messages: m }).formatMessage({ id }, values);
      said.push([screen.getAllByText(text).length, phrase.props["aria-invalid"]]);
    }
    const [atWords, below] = [
      [1, true],
      [1, false],
    ];
    expect(said).toEqual([atWords, atWords, atWords, atWords, atWords, below, below, below]);
    // A failed try keeps what was typed.
    expect(phrase).toHaveProp("value", "words");
  });

  it("asks before removing the signed-out account, in the action bar", async () => {
    const onRemove = jest.fn();
    await renderIn(<SignedOut {...signedOut} gone={null} onRemove={onRemove} />, locale, scheme);
    await fireEvent.press(screen.getByRole("button", { name: m["signedOut.remove"] }));
    expect(screen.getByText(m["signedOut.confirm"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: m["signedOut.remove"] })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: m["signedOut.confirmRemove"] }));
    expect(onRemove).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["account_deleted", "signedOut.title", "signedOut.deletedBody"],
    ["unknown_account", "signedOut.title", "signedOut.goneBody"],
    ["deletion_accepted", "signedOut.deletionTitle", "signedOut.deletionBody"],
  ] as const)(
    "names the action and says only what the hub answered on %s",
    async (gone, title, body) => {
      await renderIn(<SignedOut {...signedOut} gone={gone} onRemove={noop} />, locale, scheme);
      expect(screen.getByRole("heading", { name: m[title] })).toBeOnTheScreen();
      expect(screen.getByText(m[body])).toBeOnTheScreen();
      // The words are of use only if the hub may have the account after all.
      expect(screen.queryAllByRole("button", { name: m["account.phraseWrite"] })).toHaveLength(
        gone === "unknown_account" ? 1 : 0,
      );
      await fireEvent.press(screen.getByRole("button", { name: m["signedOut.remove"] }));
      expect(screen.getByText(m["signedOut.goneConfirm"])).toBeOnTheScreen();
      expect(screen.queryByText(m["signedOut.confirm"])).toBeNull();
    },
  );
});

describe("the profile form", () => {
  const en = MESSAGES.en;

  function api(answers: Awaited<ReturnType<AccountApi["saveProfile"]>>[]) {
    const sent: ProfileInput[] = [];
    const value: AccountApi = {
      ...memoryApi().api,
      readProfile: async () => ({ ok: true, value: null }),
      saveProfile: async (input) => {
        sent.push(input);
        return answers.shift() ?? { ok: false, problem: { kind: "unexpected" } };
      },
    };
    return { api: value, sent };
  }

  const saved = (overrides: Partial<OwnProfile>): { ok: true; value: OwnProfile } => ({
    ok: true,
    value: {
      account: "a".repeat(32),
      handle: "quill",
      display_name: "Quill",
      bio: null,
      created_at: 0,
      updated_at: 0,
      removed_fields: [],
      held_handles: [],
      next_handle_change_at: null,
      ...overrides,
    },
  });

  function renderForm(
    accountApi: AccountApi,
    props: { initial?: OwnProfile; withBio?: boolean; onSaved?: (p: OwnProfile) => void } = {},
    locale: Locale = "en",
  ) {
    return renderIn(
      <ProfileForm
        api={accountApi}
        withBio={props.withBio ?? true}
        title="Form"
        submitLabel="Save"
        onSaved={props.onSaved ?? noop}
        {...(props.initial !== undefined && { initial: props.initial })}
      />,
      locale,
    );
  }

  async function fill(handle: string, name: string, bio?: string) {
    await fireEvent.changeText(screen.getByLabelText(en["profileForm.handle"]), handle);
    await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), name);
    if (bio !== undefined)
      await fireEvent.changeText(screen.getByLabelText(en["profileForm.bio"]), bio);
    await fireEvent.press(screen.getByRole("button", { name: "Save" }));
  }

  it("sends a 60-character name and a right-to-left bio as typed, with the handle in lower case", async () => {
    const { api: accountApi, sent } = api([saved({ display_name: LONG_NAME })]);
    const onSaved = jest.fn();
    await renderForm(accountApi, { onSaved });
    await fill("Quill.Fern", LONG_NAME, RTL_NAME);
    expect(sent).toEqual([
      { handle: "quill.fern", display_name: LONG_NAME, bio: RTL_NAME, links: [], title: null },
    ]);
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("sends an empty bio as none", async () => {
    const { api: accountApi, sent } = api([saved({})]);
    await renderForm(accountApi);
    await fill("quill", "Quill", "   ");
    expect(sent[0]?.bio).toBeNull();
  });

  it("refuses a name over 60 characters and a bio over 5 line breaks before sending", async () => {
    const { api: accountApi, sent } = api([]);
    await renderForm(accountApi);
    await fill("quill", `${LONG_NAME}x`, "1\n2\n3\n4\n5\n6\n7");
    expect(screen.getByText(en["profileForm.error.nameTooLong"])).toBeOnTheScreen();
    expect(screen.getByText(en["profileForm.error.bioLineBreaks"])).toBeOnTheScreen();
    expect(sent).toEqual([]);
  });

  it.each([
    [{ field: "handle", code: "handle_taken" }, "profileForm.error.handleTaken"],
    [{ field: "handle", code: "handle_held" }, "profileForm.error.handleHeld"],
    [{ field: "handle", code: "handle_reserved" }, "profileForm.error.handleReserved"],
    [{ field: "handle", code: "handle_removed" }, "profileForm.error.handleRemoved"],
    [{ field: "handle", code: "handle_change_too_soon" }, "profileForm.error.handleTooSoon"],
    [{ field: "display_name", code: "invalid_characters" }, "profileForm.error.nameCharacters"],
    [{ field: "display_name", code: "value_removed" }, "profileForm.error.nameRemoved"],
    [{ field: "bio", code: "too_long" }, "profileForm.error.bioTooLong"],
    [{ field: "bio", code: "value_removed" }, "profileForm.error.bioRemoved"],
    [{ field: "links", code: "invalid_format" }, "links.error"],
    [{ field: "links", code: "value_removed" }, "links.removed"],
    [{ field: "title", code: "too_long" }, "title.error"],
    [{ field: "title", code: "check_mark" }, "profileForm.error.checkMark"],
    [{ field: "title", code: "value_removed" }, "title.removed"],
  ] as const)("puts the hub's refusal %j under its field", async (refusal, id) => {
    const { api: accountApi } = api([{ ok: false, problem: { kind: "field", ...refusal } }]);
    await renderForm(accountApi);
    await fill("quill", "Quill", "");
    expect(await screen.findByText(en[id])).toBeOnTheScreen();
  });

  it("sends the title and the links, one to a line, and those a decision removed only once they changed", async () => {
    const { api: accountApi, sent } = api([]);
    const { value: initial } = saved({
      links: ["https://example.org/a", "https://example.org/b"],
      title: "Moss taster",
      removed_fields: (["links", "title"] as const).map((field) => ({
        field,
        case_id: "1d".repeat(16),
      })),
    });
    await renderForm(accountApi, { initial });
    expect(screen.getByText(en["links.removed"])).toBeOnTheScreen();
    expect(screen.getByText(en["title.removed"])).toBeOnTheScreen();
    await fill("quill", "Quill");
    const field = screen.getByLabelText(en["links.label"]);
    await fireEvent.changeText(field, "example.org/b\n");
    await fireEvent.changeText(screen.getByLabelText(en["title.label"]), "Baker");
    await fill("quill", "Quill");
    const base = { handle: "quill", display_name: "Quill", bio: null };
    const changed = { links: ["https://example.org/b"], title: "Baker" };
    expect(sent).toEqual([base, { ...base, ...changed }]);
  });

  it("says which value was removed and sends it only once it changed", async () => {
    const { api: accountApi, sent } = api([]);
    const { value: initial } = saved({
      bio: "Eats moss.",
      removed_fields: [{ field: "bio", case_id: "1d".repeat(16) }],
    });
    await renderForm(accountApi, { initial });
    expect(screen.getByText(en["profileForm.error.bioRemoved"])).toBeOnTheScreen();
    await fill("quill", "Quill Fern");
    await fill("quill", "Quill Fern", "Grows moss.");
    expect(screen.queryByText(en["profileForm.error.bioRemoved"])).toBeNull();
    const kept = { handle: "quill", display_name: "Quill Fern", links: [], title: null };
    expect(sent).toEqual([kept, { ...kept, bio: "Grows moss." }]);
  });

  it("says when the handle can change again", async () => {
    const retryAt = Date.UTC(2027, 0, 5) / 1000;
    const { api: accountApi } = api([
      {
        ok: false,
        problem: { kind: "field", field: "handle", code: "handle_change_too_soon", retryAt },
      },
    ]);
    await renderForm(accountApi);
    await fill("quill", "Quill", "");
    expect(await screen.findByText(/January 5, 2027/)).toBeOnTheScreen();
  });

  it("names the date of the next handle change in the hint when editing", async () => {
    const { api: accountApi } = api([]);
    const initial = saved({ next_handle_change_at: Date.UTC(2027, 1, 1) / 1000 })
      .value as OwnProfile;
    await renderForm(accountApi, { initial }, "de");
    expect(screen.getByText(/1\. Februar 2027/)).toBeOnTheScreen();
    expect(screen.getByDisplayValue("quill")).toBeOnTheScreen();
  });

  it("shows a general problem below the fields and keeps what was typed", async () => {
    const { api: accountApi } = api([{ ok: false, problem: { kind: "unreachable" } }]);
    await renderForm(accountApi);
    await fill("quill", LONG_NAME, "");
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.getByDisplayValue(LONG_NAME)).toBeOnTheScreen();
  });

  it("asks only for the handle and the name during onboarding", async () => {
    const { api: accountApi } = api([]);
    await renderForm(accountApi, { withBio: false });
    expect(screen.queryByLabelText(en["profileForm.bio"])).toBeNull();
  });
});

describe("problem messages", () => {
  const PROBLEMS: Problem[] = [
    { kind: "unreachable" },
    { kind: "server" },
    { kind: "clock" },
    { kind: "refused" },
    { kind: "rate_limited" },
    { kind: "rate_limited", retryAt: 1_800_000_000 },
    { kind: "device_not_accepted" },
    { kind: "creation_refused" },
    { kind: "account_deleted" },
    { kind: "storage" },
    { kind: "unexpected" },
    { kind: "field", field: "handle", code: "too_short" },
    { kind: "field", field: "display_name", code: "too_long" },
    { kind: "field", field: "bio", code: "invalid_characters" },
  ];

  it.each(PROBLEMS)("has a sentence for %j in both languages, with no codes", (problem) => {
    const { id } = messageOf(problem);
    for (const locale of ["en", "de"] as const) {
      const message = MESSAGES[locale][id];
      expect(message).toMatch(/\.$/);
      expect(message).not.toMatch(/_|\b[45]\d\d\b/);
    }
  });
});
