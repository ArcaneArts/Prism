import { expect, it } from "vitest";
import { filePool } from "./filePool";

it("shares slots across file selections, starts the next file promptly and drops removed work", async () => {
  const pool = filePool(2);
  const started: string[] = [];
  const finish = new Map<string, () => void>();
  const run = (...ids: string[]) => pool.run(ids.map(id => ({ id })), ({ id }) => {
    started.push(id);
    return new Promise<void>(resolve => finish.set(id, resolve));
  });
  const first = run("one", "two", "three");
  const second = run("four", "five");
  expect(started).toEqual(["one", "two"]);
  pool.remove("three");
  finish.get("two")?.();
  await Promise.resolve();
  expect(started).toEqual(["one", "two", "four"]);
  pool.clear();
  finish.get("one")?.();
  finish.get("four")?.();
  await Promise.all([first, second]);
  expect(started).toEqual(["one", "two", "four"]);
});

it("starts a new selection while the last slot is finishing", async () => {
  const pool = filePool(1);
  const started: string[] = [];
  const run = (id: string) => pool.run([{ id }], async entry => { started.push(entry.id); });
  const first = run("first");
  await Promise.resolve();
  await Promise.all([first, run("next")]);
  expect(started).toEqual(["first", "next"]);
});
