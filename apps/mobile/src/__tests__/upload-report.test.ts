import { UploadReport } from "../state/uploadReport";

const at = (heldBytes: number) =>
  ({ stage: "uploading", held: 0, total: 1, heldBytes, totalBytes: 100 }) as const;

it("says when an upload begins, is half there, stops, goes on and has to start again, and no part between", () => {
  const said: string[] = [];
  const report = new UploadReport((id) => said.push(id), true);
  const heard = (step: () => unknown) => {
    said.length = 0;
    step();
    return said.map((id) => id.replace("compose.upload.", ""));
  };
  expect(heard(() => report.told(at(0)))).toEqual(["begins"]);
  expect(heard(() => report.told(at(20)))).toEqual([]);
  expect(heard(() => report.told(at(60)))).toEqual(["half"]);
  expect(heard(() => report.told(at(70)))).toEqual([]);
  expect(heard(() => report.pause("network"))).toEqual(["gone"]);
  // The next run finds what was there, which is no more than before.
  expect(heard(() => report.told(at(70)))).toEqual([]);
  expect(heard(() => report.told(at(80)))).toEqual(["goesOn"]);
  expect(heard(() => report.told(at(0)))).toEqual(["again"]);
  expect(heard(() => report.told(at(60)))).toEqual([]);
  expect(report.upload).toEqual({ arrived: 60, size: 100, again: true });
  report.told({ ...at(100), stage: "registering" });
  expect(report.upload).toBeNull();
  // The provider lost it since.
  expect(heard(() => report.told(at(0)))).toEqual(["again"]);
});

it("does not say that half is there to somebody who goes on past it after a stop", () => {
  const said: string[] = [];
  const report = new UploadReport((id) => said.push(id), true);
  report.told(at(60));
  report.told(at(70));
  expect(said).toEqual(["compose.upload.goesOn"]);
});
