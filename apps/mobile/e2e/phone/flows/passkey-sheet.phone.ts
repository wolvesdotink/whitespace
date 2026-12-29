// TRIAL ONLY: what Android shows for a passkey on this emulator. Asserts
// nothing, and photographs all.

import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import { test } from "../phone";

const run = promisify(execFile);
const sh = async (command: string): Promise<string> => {
  const { stdout } = await run("adb", ["shell", command], { maxBuffer: 64 << 20 }).catch((error) => ({
    stdout: `FAILED ${error}`,
  }));
  return stdout.trim();
};

test("passkey sheet", async ({ phone }, info) => {
  const out = info.outputPath("sheet");
  mkdirSync(out, { recursive: true });
  const notes: string[] = [];
  const note = (line: string) => {
    notes.push(line);
    console.log(`SHEET ${line}`);
  };
  const shot = async (name: string) => {
    const focus = await sh("dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'");
    note(`${name}: ${focus.replace(/\s+/g, " ")}`);
    const { stdout } = await run("adb", ["exec-out", "screencap", "-p"], {
      encoding: "buffer",
      maxBuffer: 64 << 20,
    });
    writeFileSync(join(out, `${name}.png`), stdout);
  };
  const texts = async (name: string) => {
    const { stdout } = await run("maestro", ["hierarchy"], { maxBuffer: 64 << 20 });
    const shown = [...stdout.matchAll(/"(?:text|accessibilityText)" : "([^"]+)"/g)].map(([, t]) => t);
    note(`${name} says: ${[...new Set(shown)].join(" | ")}`);
  };
  const watch = async (name: string) => {
    for (const second of [1, 3, 6, 12]) {
      await new Promise((resolve) => setTimeout(resolve, second * 500));
      await shot(`${name}-${second}`);
    }
    await texts(name);
  };
  note(`android ${await sh("getprop ro.build.fingerprint")}`);
  note(`gms ${await sh("dumpsys package com.google.android.gms | grep -m1 versionName")}`);
  note(`accounts ${await sh("dumpsys account | grep -m3 -E 'Accounts:|Account {'")}`);
  note(`providers ${await sh("settings get secure credential_service")}`);
  note(`primary ${await sh("settings get secure credential_service_primary")}`);
  note(`autofill ${await sh("settings get secure autofill_service")}`);
  note(`known ${await sh("cmd package query-services -a android.service.credentials.CredentialProviderService --brief")}`);
  note(`feature ${await sh("pm list features | grep -i credential")}`);
  note(`service ${(await sh("dumpsys credential")).slice(0, 1500)}`);
  note(`lock ${await sh("locksettings get-disabled")}`);

  const inApp = async () => (await sh("dumpsys window | grep mCurrentFocus")).includes("MainActivity");
  const step = async (name: string, file: string, values: Record<string, string> = {}) => {
    try {
      await phone.run(file, values);
    } catch (error) {
      note(`${name}: ${file} did not go. ${String(error).slice(-300)}`);
    }
    await watch(name);
  };
  // What a person does: a finger on the button above the bar. Maestro taps by
  // text and does not find it, because the window of the bar covers the page.
  const size = (await sh("wm size")).match(/(\d+)x(\d+)\s*$/);
  const [width, height] = [Number(size?.[1]), Number(size?.[2])];
  note(`screen ${width}x${height}`);
  const touch = async (name: string, part: number) => {
    const at = `${Math.round(width / 2)} ${Math.round(height * part)}`;
    await sh(`input tap ${at}`);
    note(`${name}: touched ${at}`);
    await watch(name);
  };
  for (const time of ["a", "b"]) {
    await step(`${time}-1-sign-in`, "passkey-sign-in");
    // Where "Sign in with 24 words" stands while the bar is open.
    await touch(`${time}-2-first-touch`, 0.342);
    // And where it stands under the sentence that no passkey was used.
    if (await inApp()) await step(`${time}-3-by-text`, "passkey-words");
    else await touch(`${time}-3-second-touch`, 0.342);
  }
  note(`log ${await sh("logcat -d | grep -iE 'credential|passkey|fido' | tail -n 120")}`);
  writeFileSync(join(out, "notes.txt"), notes.join("\n"));
});
