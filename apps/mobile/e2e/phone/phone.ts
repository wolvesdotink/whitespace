// The phone that a flow drives, and the hub that its app talks to.

import { execFile, spawn } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync } from "node:fs";
import { basename, extname, join } from "node:path";
import { promisify } from "node:util";
import { test as base, expect, type TestInfo } from "@playwright/test";
import { startHub, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { text } from "../support/messages";
import { port, seed, web } from "./hub.json";

const APP = "ink.wolves.whitespace";
/** `TYPE_MASK_CLASS` with `TYPE_MASK_VARIATION` of an `inputType`. */
const CLASS_AND_VARIATION = 0xfff;
/** `IME_FLAG_NO_PERSONALIZED_LEARNING` of `imeOptions`. */
const NO_PERSONALIZED_LEARNING = 0x1000000;
const run = promisify(execFile);

/**
 * Maestro starts anew for each step. Its own helper stays on the phone, and
 * the short run is not worth Java's slow compiler.
 */
const maestro = (command: string, ...args: string[]) =>
  run("maestro", [command, "--no-reinstall-driver", ...args], {
    maxBuffer: 64 << 20,
    env: { ...process.env, JAVA_OPTS: "-XX:TieredStopAtLevel=1 -XX:+UseSerialGC" },
  });

/** What `adb` answers. */
async function adb(...args: string[]): Promise<string> {
  const { stdout } = await run("adb", args, { maxBuffer: 64 << 20 });
  return stdout;
}

/** A view as `maestro hierarchy` prints it. */
interface View {
  readonly attributes?: { readonly text?: string; readonly bounds?: string };
  readonly children?: readonly View[];
}

function* views(view: View): Generator<View> {
  yield view;
  for (const child of view.children ?? []) yield* views(child);
}

const isMessage = (id: string): id is MessageId => Object.hasOwn(MESSAGES.en, id);

/** `words` as a pattern that matches them alone: Maestro takes every text for a pattern. */
const exactly = (words: string) => words.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");

export class Phone {
  private steps = 0;
  /** What the person gave the app so far. */
  private readonly given: string[] = [];

  constructor(private readonly info: TestInfo) {}

  /**
   * Runs `steps/<name>.yaml`. A name in capitals there stands for one of
   * `values`; any other, such as `welcome_create`, for the app's own sentence
   * `welcome.create`. Then the app has the permissions that a person gave it,
   * in this step (`gives`) or before, and no other.
   */
  async run(
    name: string,
    values: Readonly<Record<string, string>> = {},
    gives: readonly string[] = [],
  ): Promise<void> {
    const file = join(__dirname, "steps", `${name}.yaml`);
    const names = readFileSync(file, "utf8").matchAll(/\$\{(\w+)\}/g);
    const args = [...new Set([...names].map(([, found = ""]) => found))].flatMap((found) => {
      const id = found.replaceAll("_", ".");
      const value = values[found] ?? (isMessage(id) ? exactly(text(id)) : undefined);
      if (value === undefined) throw new Error(`${file}: nothing gives \${${found}}`);
      return ["-e", `${found}=${value}`];
    });
    this.steps += 1;
    const out = this.info.outputPath(`${this.steps}-${name}`);
    mkdirSync(out, { recursive: true });
    const film = spawn("adb", ["shell", "screenrecord", "--bit-rate", "2M", "/sdcard/film.mp4"]);
    const filmed = new Promise((resolve) => film.once("close", resolve));
    try {
      await maestro("test", "--no-ansi", "--test-output-dir", out, ...args, file);
    } catch (error) {
      const said = error instanceof Error && "stdout" in error ? error.stdout : error;
      throw new Error(`The step ${name} failed.\n${said}`);
    } finally {
      // It writes the end of the film once it is told to stop.
      await adb("shell", "pkill", "-INT", "screenrecord").catch(() => "");
      await filmed;
      await adb("pull", "/sdcard/film.mp4", join(out, "film.mp4")).catch(() => "");
    }
    this.given.push(...gives);
    expect(await this.permissions(), `the permissions after ${name}`).toEqual(this.given);
  }

  /** Puts `file` among the videos of the phone's camera, as `name`. */
  async keep(file: string, name: string): Promise<void> {
    await adb("push", file, `/sdcard/DCIM/Camera/${name}`);
    const volume = ["--uri", "content://media", "--arg", "external_primary"];
    await adb("shell", "content", "call", "--method", "scan_volume", ...volume);
  }

  /** The permissions that the app holds and that Android asks a person for. */
  private async permissions(): Promise<string[]> {
    const all = await adb("shell", "dumpsys", "package", APP);
    return [...all.matchAll(/^\s+(\S+): granted=true, flags=/gm)].map(([, name = ""]) => name);
  }

  /** What the screen shows, from the top. */
  private async screen(): Promise<View[]> {
    const { stdout } = await maestro("hierarchy");
    await this.info.attach("the screen", { body: stdout, contentType: "text/plain" });
    const screen: View = JSON.parse(stdout.slice(stdout.indexOf("{")));
    return [...views(screen)];
  }

  /** The texts on the screen that are one word in small letters, in order. */
  async words(): Promise<string[]> {
    const texts = (await this.screen()).map((view) => view.attributes?.text ?? "");
    return texts.filter((shown) => /^[a-z]+$/.test(shown));
  }

  /** How high `shown` stands on the screen, in pixels. */
  async heightOf(shown: string): Promise<number> {
    const view = (await this.screen()).find(({ attributes }) => attributes?.text === shown);
    const [, top, bottom] =
      /^\[\d+,(\d+)\]\[\d+,(\d+)\]$/.exec(view?.attributes?.bounds ?? "") ?? [];
    if (top === undefined || bottom === undefined) throw new Error(`"${shown}" is not there.`);
    return Number(bottom) - Number(top);
  }

  /** What the keyboard was told of the field in use, in the values of Android's `EditorInfo`. */
  async keyboard(): Promise<{ field: string; kind: number; mayLearn: boolean }> {
    const state = await adb("shell", "dumpsys", "input_method");
    await this.info.attach("the keyboard", { body: state, contentType: "text/plain" });
    const [, type, options] = /inputType=0x([0-9a-f]+) imeOptions=0x([0-9a-f]+)/.exec(state) ?? [];
    const field = /fieldId=(\S+)/.exec(state)?.[1];
    const shown = state.includes("mInputShown=true");
    if (!shown || type === undefined || options === undefined || field === undefined) {
      throw new Error("No field has the keyboard.");
    }
    return {
      field,
      kind: Number.parseInt(type, 16) & CLASS_AND_VARIATION,
      mayLearn: (Number.parseInt(options, 16) & NO_PERSONALIZED_LEARNING) === 0,
    };
  }

  /**
   * Types into the field in use, word by word. Maestro takes half a second for
   * each letter, and a slow phone a whole one for each letter that still waits
   * once Maestro looks at the screen.
   */
  async type(words: string): Promise<void> {
    if (!/^[a-z ]+$/.test(words)) throw new Error("The phone's shell would read more into it.");
    const typed = words.split(/(?= )/).map((word) => `input text ${word.replace(" ", "%s")}`);
    await adb("shell", typed.join("; "));
  }

  /** Sets the size of the system's text, as a person does in the settings. */
  async textSize(scale: number): Promise<void> {
    await adb("shell", "settings", "put", "system", "font_scale", `${scale}`);
  }

  /** Whether things move on the phone, as a person sets it for the whole system. */
  async motion(on: boolean): Promise<void> {
    await adb("shell", "settings", "put", "global", "transition_animation_scale", on ? "1" : "0");
  }

  /** The number of the app's process, which another run of the app does not share. */
  async process(): Promise<string> {
    return (await adb("shell", "pidof", APP)).trim();
  }

  /**
   * Resolves once the app began a photo as AVIF and is done with it. Call it
   * before the step that gives the app the photo: nothing on the screen tells.
   */
  async encodedPhoto(): Promise<void> {
    // The phone looks by itself: a small photo is done before `adb` asks twice.
    const encodes = "ps -A -T -o CMD | grep -qx ws-photo";
    const look = `until ${encodes}; do :; done; while ${encodes}; do :; done`;
    await adb("shell", `timeout 120 sh -c '${look}'`);
  }

  /** Android ends the app behind others, as it does to free memory. */
  async endedBehindOthers(): Promise<void> {
    await adb("shell", "input", "keyevent", "KEYCODE_HOME");
    await this.ended();
  }

  /** Android ends the app while another one shows. */
  async ended(): Promise<void> {
    // It ends no app that is still on its way to the back.
    await expect(async () => {
      await adb("shell", "am", "kill", APP);
      expect(await adb("shell", "ps", "-A", "-o", "NAME")).not.toMatch(`${APP}\n`);
    }).toPass({ timeout: 20_000 });
  }

  /** Ends the app wherever it is, as "Force stop" in the settings does. */
  async stop(): Promise<void> {
    await adb("shell", "am", "force-stop", APP);
  }

  /**
   * Opens `path` of the web app as another app does with a link. Android asks
   * the web's server once whether our app may have its links. No server answers
   * for this address, so the flow says the yes.
   */
  async openLink(path: string): Promise<void> {
    const { host } = new URL(web);
    await adb("shell", "pm", "set-app-links", "--package", APP, "2", host);
    const link = ["-a", "android.intent.action.VIEW", "-c", "android.intent.category.BROWSABLE"];
    await adb("shell", "am", "start", ...link, "-d", `${web}${path}`);
  }

  /** The files in the app's own folder. */
  async files(): Promise<string[]> {
    const all = await adb("shell", "su", "0", "find", `/data/data/${APP}`, "-type", "f");
    return all
      .split("\n")
      .filter((file) => file !== "")
      .sort();
  }

  /** Puts what helps to understand a failure into the report. */
  async explain(): Promise<void> {
    const log = await adb("logcat", "-d", "-v", "time");
    await this.info.attach("the phone's log", { body: log, contentType: "text/plain" });
    const kinds: Record<string, string> = { ".png": "image/png", ".mp4": "video/mp4" };
    const files = readdirSync(this.info.outputDir, { recursive: true, encoding: "utf8" });
    for (const file of files) {
      const contentType = kinds[extname(file)];
      if (contentType === undefined) continue;
      const path = join(this.info.outputDir, file);
      await this.info.attach(basename(file), { path, contentType });
    }
  }
}

export const test = base.extend<{ phone: Phone }, { hub: TestHub }>({
  hub: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads the names from the pattern.
    async ({}, use) => {
      const hub = await startHub({
        env: { WS_TEST_HUB_ROOT_SEED: seed, WS_TEST_HUB_PORT: `${port}`, WS_TEST_HUB_AVIF: "yes" },
      });
      // The app finds the hub at the phone's own address.
      await adb("reverse", `tcp:${port}`, `tcp:${port}`);
      await use(hub);
      await hub.stop();
    },
    { scope: "worker", timeout: 120_000 },
  ],
  phone: async ({ hub: _hub }, use, info) => {
    await adb("logcat", "-c");
    const phone = new Phone(info);
    await phone.textSize(1);
    await phone.motion(true);
    await use(phone);
    await phone.stop();
    if (info.status !== info.expectedStatus) await phone.explain();
  },
});
export { expect };
