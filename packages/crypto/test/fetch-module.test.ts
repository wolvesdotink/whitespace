import { fetchModule } from "../src/fetchModule.ts";

/** The smallest module. */
const EMPTY = Uint8Array.from([0, 97, 115, 109, 1, 0, 0, 0]);
const headers = { "content-type": "application/wasm" };

afterEach(() => jest.restoreAllMocks());

test("a module comes from the page's own origin alone, and one that fails is asked for again", async () => {
  const fetch = jest
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(new Response(null, { status: 404, headers }))
    .mockResolvedValueOnce(new Response(EMPTY, { headers: { "content-type": "text/html" } }))
    .mockResolvedValueOnce(new Response(EMPTY, { headers }));
  const load = fetchModule("/assets/module.wasm");
  await expect(load()).rejects.toThrow();
  await expect(load()).rejects.toThrow();
  const module = await load();
  expect(module).toBeInstanceOf(WebAssembly.Module);
  expect(await load()).toBe(module);
  const asked = ["/assets/module.wasm", { mode: "same-origin" }];
  expect(fetch.mock.calls).toEqual([asked, asked, asked]);
});
