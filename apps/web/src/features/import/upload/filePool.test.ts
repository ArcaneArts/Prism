import { expect, it, vi } from "vitest";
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

it("lends the slot of a file that waits for the user and puts it first in line after its retry", async () => {
  const pool = filePool(1);
  const started: string[] = [];
  const finish = new Map<string, () => void>();
  let answer: (retry: boolean) => void = () => {};
  const decision = new Promise<boolean>(resolve => { answer = resolve; });
  const { signal } = new AbortController();
  const work = (id: string) => new Promise<void>(resolve => {
    started.push(id);
    finish.set(id, resolve);
  });
  const run = pool.run([{ id: "refused" }, { id: "second" }, { id: "third" }], async ({ id }, pause) => {
    if (id === "refused") await pause(decision, signal);
    await work(id);
  });
  await vi.waitFor(() => expect(started).toEqual(["second"]));
  answer(true);
  await Promise.resolve();
  expect(started).toEqual(["second"]);
  finish.get("second")?.();
  await vi.waitFor(() => expect(started).toEqual(["second", "refused"]));
  finish.get("refused")?.();
  await vi.waitFor(() => expect(started).toEqual(["second", "refused", "third"]));
  finish.get("third")?.();
  await run;
});

it("lets a file go on without a slot once the user gives it up, and keeps the limit", async () => {
  const pool = filePool(1);
  const stop = new AbortController();
  const order: string[] = [];
  let finishLong: () => void = () => {};
  const long = new Promise<void>(resolve => { finishLong = resolve; });
  const run = pool.run([{ id: "refused" }, { id: "long" }, { id: "next" }], async ({ id }, pause) => {
    if (id === "refused") await pause(Promise.resolve(true), stop.signal);
    order.push(id);
    if (id === "long") await long;
  });
  await vi.waitFor(() => expect(order).toEqual(["long"]));
  stop.abort();
  await vi.waitFor(() => expect(order).toEqual(["long", "refused"]));
  await Promise.resolve();
  expect(order).toEqual(["long", "refused"]);
  finishLong();
  await run;
  expect(order).toEqual(["long", "refused", "next"]);
});
