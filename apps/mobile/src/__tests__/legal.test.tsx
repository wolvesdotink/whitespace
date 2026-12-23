// The operator's legal texts as pages of the app, and the words about age
// and terms before an account is made, with the hub's answers in place of
// the hub.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { useState } from "react";
import { Linking } from "react-native";
import LegalRoute from "../app/legal-texts/[document]";
import type { LegalText } from "../legal/useLegalText";
import { Welcome } from "../onboarding/OnboardingScreens";
import type { SignUp } from "../onboarding/useSignUp";
import type { Problem } from "../session/problems";
import { problem } from "../testing/fakeHub";
import { deferred, memoryApi } from "../testing/memoryApi";
import { type Look, renderScreens } from "../testing/screens";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

const { en, de } = MESSAGES;

const TERMS: LegalText = {
  language: "en",
  applies_from: "2027-01-01",
  blocks: [
    { kind: "heading", text: "Who may use it" },
    {
      kind: "paragraph",
      runs: [
        { text: "<b>Ask</b> ", href: null },
        { text: "us", href: "mailto:help@example.org" },
        { text: " or ", href: null },
        { text: "a script", href: "javascript:alert(1)" },
        { text: " or ", href: null },
        { text: "a bank", href: "https://bank.example@evil.example" },
      ],
    },
    { kind: "list", items: [[{ text: "Be 16 or older", href: null }]] },
  ],
};
const NONE = problem(404, "no_legal_texts");

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
afterEach(() => {
  globals.fetch = original;
});

type Answer = { status: number; body: unknown } | "lost";

/** What the hub says about who can create an account. */
let signUp: SignUp | Promise<SignUp>;
beforeEach(() => {
  signUp = "everybody";
});

/** Answers the reads of texts in order, the last one again and again, and records them. */
function hub(...answers: (Answer | Promise<Answer>)[]) {
  const reads: { url: string; cache: string | null }[] = [];
  globals.fetch = async (url: string, init: RequestInit) => {
    if (url.endsWith("/identity/sign-up")) {
      return new Response(JSON.stringify({ sign_up: await signUp }), {
        headers: { "Content-Type": "application/json" },
      });
    }
    reads.push({ url, cache: new Headers(init.headers).get("cache-control") });
    const answer = await (answers.length > 1 ? answers.shift() : answers[0]);
    if (answer === undefined || answer === "lost") throw new TypeError("connection reset");
    const headers = {
      "Content-Type": `application/${answer.status === 200 ? "" : "problem+"}json`,
    };
    return new Response(JSON.stringify(answer.body), { status: answer.status, headers });
  };
  return reads;
}

const button = (name: string) => screen.findByRole("button", { name });

async function open(url: string, look?: Look, onCreate = () => {}) {
  await renderScreens(
    memoryApi().api,
    {
      index: () => <Welcome busy={false} problem={null} onCreate={onCreate} />,
      "legal-texts/[document]": LegalRoute,
    },
    url,
    look,
  );
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
}

it("draws a text as text, and opens a link to a safe address only on a press", async () => {
  const reads = hub({ status: 200, body: TERMS });
  const opened = jest.spyOn(Linking, "openURL").mockResolvedValue();
  await open("/legal-texts/terms");
  expect(await screen.findByRole("heading", { name: "Who may use it" })).toBeOnTheScreen();
  // Past any cache: a person accepts the terms of now.
  expect(reads).toEqual([{ url: "https://hub.example/legal/terms/en", cache: "no-cache" }]);
  expect(screen.getByRole("heading", { name: en["legal.terms"] })).toBeOnTheScreen();
  expect(screen.getByText("Applies from January 1, 2027.")).toBeOnTheScreen();
  expect(screen.getByText("Be 16 or older")).toBeOnTheScreen();
  expect(screen.getByText("<b>Ask</b> us or a script or a bank")).toBeOnTheScreen();
  // An address that would run code or hides its host is no link.
  expect(screen.getAllByRole("link")).toHaveLength(1);
  expect(opened).not.toHaveBeenCalled();
  await fireEvent.press(screen.getByRole("link", { name: "us" }));
  expect(opened.mock.calls).toEqual([["mailto:help@example.org"]]);
});

it("says so when the text or the terms to accept are in the other language only", async () => {
  hub({ status: 200, body: TERMS });
  await open("/legal-texts/terms", { locale: "de" });
  const only = "Dieser Server veröffentlicht diesen Text nur auf Englisch.";
  expect(await screen.findByText(only)).toBeOnTheScreen();
  await screen.unmount();
  await open("/", { locale: "de" });
  expect(await screen.findByRole("button", { name: de["welcome.create"] })).toBeOnTheScreen();
  expect(screen.getByText(/seine Nutzungsbedingungen nur auf Englisch/)).toBeOnTheScreen();
});

it("never leaves a page empty: a failed read can be tried again, and no texts are named so", async () => {
  hub("lost", NONE);
  await open("/legal-texts/contact");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await fireEvent.press(await button(en["common.tryAgain"]));
  expect(await screen.findByText(en["legal.none"])).toBeOnTheScreen();
  await screen.unmount();
  // A server without these terms can have all the others.
  hub(NONE);
  await open("/legal-texts/support");
  expect(await screen.findByText(en["legal.noSupport"])).toBeOnTheScreen();
});

it("offers to create an account only once the terms can be read, beside the words that accept them", async () => {
  const first = deferred<Answer>();
  hub(first.promise, { status: 200, body: TERMS });
  const onCreate = jest.fn();
  await open("/", undefined, onCreate);
  const create = () => screen.queryByRole("button", { name: en["welcome.create"] });
  expect(screen.getByText(en["welcome.readingTerms"])).toBeOnTheScreen();
  expect(create()).toBeNull();
  first.resolve("lost");
  await fireEvent.press(await button(en["common.tryAgain"]));
  await button(en["welcome.create"]);
  expect(onCreate).not.toHaveBeenCalled();
  expect(
    screen.getByText(/at least 16 years old. By creating an account you .* accept the terms/),
  ).toBeOnTheScreen();
  await fireEvent.press(await button(en["welcome.create"]));
  expect(onCreate).toHaveBeenCalledTimes(1);
  await fireEvent.press(screen.getByRole("link", { name: "terms" }));
  expect(await screen.findByRole("heading", { name: en["legal.terms"] })).toBeOnTheScreen();
});

/** The welcome screen of a hub that refuses every acceptance. */
function Refusing({ onCreate }: { onCreate: (terms?: LegalText) => void }) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const create = (terms?: LegalText) => {
    onCreate(terms);
    setProblem({ kind: "terms_changed" });
  };
  return <Welcome busy={false} problem={problem} onCreate={create} />;
}

it("reads the terms again once the server refused them, and hands over the ones it then holds", async () => {
  const changed = deferred<Answer>();
  const now = { ...TERMS, applies_from: "2027-02-01" };
  hub({ status: 200, body: TERMS }, changed.promise);
  const accepted: unknown[] = [];
  const index = () => <Refusing onCreate={(terms) => accepted.push(terms)} />;
  await renderScreens(memoryApi().api, { index }, "/");
  jest.useRealTimers();
  await fireEvent.press(await button(en["welcome.create"]));
  expect(await screen.findByText(en["welcome.readingTerms"])).toBeOnTheScreen();
  expect(screen.getByText(en["problem.termsChanged"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["welcome.create"] })).toBeNull();
  changed.resolve({ status: 200, body: now });
  await fireEvent.press(await button(en["welcome.create"]));
  expect(accepted).toEqual([TERMS, now]);
});

it("asks nobody to accept terms that the server does not publish", async () => {
  hub(NONE);
  await open("/");
  await button(en["welcome.create"]);
  expect(screen.getByText(/at least 16 years old\. .* publishes no terms/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("link", { name: en["legal.contact"] }));
  expect(await screen.findByText(en["legal.none"])).toBeOnTheScreen();
});

it("asks for the invitation before it offers an account, and holds nothing else up meanwhile", async () => {
  const says = deferred<SignUp>();
  signUp = says.promise;
  hub({ status: 200, body: TERMS });
  const onCreate = jest.fn();
  await open("/", undefined, onCreate);
  expect(await screen.findByText(/By creating an account you/)).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["welcome.signIn"] })).toBeEnabled();
  expect(screen.queryByRole("button", { name: en["welcome.create"] })).toBeNull();
  says.resolve("invited");
  expect(await button(en["welcome.create"])).toBeDisabled();
  await fireEvent.changeText(screen.getByLabelText(en["welcome.invitation"]), "10ab cdef");
  await fireEvent.press(await button(en["welcome.create"]));
  expect(onCreate.mock.calls).toEqual([[TERMS, "10ab cdef"]]);
});

it("goes by the last answer about who can sign up, and offers another try without waiting for one", async () => {
  const slow = deferred<SignUp>();
  signUp = slow.promise;
  hub("lost", { status: 200, body: TERMS });
  await open("/");
  const again = await button(en["common.tryAgain"]);
  signUp = "everybody";
  await fireEvent.press(again);
  await button(en["welcome.create"]);
  await act(async () => slow.resolve("nobody"));
  expect(screen.queryByText(en["welcome.closed"])).toBeNull();
});

it("says that nobody can sign up, and still offers the sign-in, the texts and the report", async () => {
  signUp = "nobody";
  hub({ status: 200, body: TERMS });
  await open("/");
  expect(await screen.findByText(en["welcome.closed"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["welcome.create"] })).toBeNull();
  for (const link of ["welcome.signIn", "legal.privacy", "openReport.title"] as const) {
    expect(screen.getByRole("link", { name: en[link] })).toBeEnabled();
  }
});
