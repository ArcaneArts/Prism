import { expect, it, vi } from "vitest";
import { droppedFiles } from "./uploadSelection";

function transfer(...entries: FileSystemEntry[]) {
  const items = entries.map(entry => ({ kind: "file", webkitGetAsEntry: () => entry }));
  return { items } as unknown as DataTransfer;
}

function file(name: string) {
  return {
    name, isFile: true, isDirectory: false,
    file: vi.fn((done: FileCallback) => done(new File(["lyrics"], name))),
  } as unknown as FileSystemFileEntry;
}

function directory(name: string, ...batches: FileSystemEntry[][]) {
  return {
    name, isFile: false, isDirectory: true,
    createReader: () => ({ readEntries: (done: FileSystemEntriesCallback) => done(batches.shift() ?? []) }),
  } as unknown as FileSystemDirectoryEntry;
}

it("captures all roots synchronously and reads every batch without opening hidden descendants", async () => {
  const hidden = file(".ignored");
  const nested = directory("Season 1", [file("01.m4a")], [hidden, file("02.m4a")]);
  const data = transfer(directory("Series", [nested]), file("01.m4a"));
  const selected = droppedFiles(data, new AbortController().signal);
  Array.from(data.items).forEach(item => { item.webkitGetAsEntry = () => null; });
  expect((await selected).map(f => f.relativePath)).toEqual(["Series/Season 1/01.m4a", "Series/Season 1/02.m4a", "01.m4a"]);
  expect(hidden.file).not.toHaveBeenCalled();
});

it("stops before opening another file when the upload owner changes", async () => {
  const controller = new AbortController();
  const next = file("later.pdf");
  const data = transfer(directory("Books", [file("first.pdf"), next]));
  const result = droppedFiles(data, controller.signal);
  controller.abort();
  await expect(result).rejects.toMatchObject({ name: "AbortError" });
  expect(next.file).not.toHaveBeenCalled();
});

it("rejects an incomplete drop instead of staging a partial folder", async () => {
  const missing = file("missing.pdf");
  vi.mocked(missing.file).mockImplementation((_done, fail) => fail?.(new DOMException("Unavailable", "NotFoundError")));
  await expect(droppedFiles(transfer(file("one.pdf"), missing), new AbortController().signal))
    .rejects.toMatchObject({ name: "NotFoundError" });
});
