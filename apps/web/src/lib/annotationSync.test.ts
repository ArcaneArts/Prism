import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AnnotationDto, CreateAnnotationRequest } from "@prism/api-client";
import type { ProgressTarget } from "@prism/player";

const client = vi.hoisted(() => ({
  createAnnotation: vi.fn(), updateAnnotation: vi.fn(), deleteAnnotation: vi.fn(), listAnnotations: vi.fn(),
}));
const session = vi.hoisted(() => ({ target: null as ProgressTarget | null }));
vi.mock("./store", () => ({ prismClient: client }));
vi.mock("./progressSync", () => ({ confirmedProgressTarget: () => session.target }));

import { changeNote, createNote, pendingAnnotations, replayAnnotations, restoreSyncedNote } from "./annotationSync";

const request: CreateAnnotationRequest = { kind: "bookmark", locator: { type: "audio_time", position_ms: 2400 } };
const original: AnnotationDto = {
  ...request, id: "id", item_id: "book", note_markdown: "Original",
  created_at: "2026-12-22T04:00:00.124Z", updated_at: "2026-12-22T04:00:01.123456Z",
};
const offline = new TypeError("Network unavailable");
const data = new Map<string, string>();
let controller: AbortController;
let owner: ProgressTarget;

beforeEach(() => {
  vi.resetAllMocks();
  data.clear();
  vi.stubGlobal("localStorage", {
    get length() { return data.size; },
    key: (i: number) => [...data.keys()][i],
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  controller = new AbortController();
  owner = { owner: "server|user|reader", profileKey: "reader", signal: controller.signal };
  session.target = owner;
});

afterEach(() => vi.unstubAllGlobals());

describe("annotation replay", () => {
  it("creates one LAN bookmark and uses the same ID after losing the reply", async () => {
    vi.stubGlobal("crypto", { getRandomValues: crypto.getRandomValues.bind(crypto) });
    client.createAnnotation.mockRejectedValueOnce(offline);
    const draft = (await createNote(owner, "book", request))!;
    expect(draft.id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    client.createAnnotation.mockResolvedValueOnce({ ...draft, note_markdown: null, color: null });
    session.target = null;
    await replayAnnotations();
    session.target = { ...owner, owner: "server|user|main", profileKey: "user" };
    await replayAnnotations();
    expect(client.createAnnotation).toHaveBeenCalledTimes(1);
    session.target = owner;
    await Promise.all([replayAnnotations(), replayAnnotations()]);
    expect(client.createAnnotation).toHaveBeenCalledTimes(2);
    for (const [, req] of client.createAnnotation.mock.calls) {
      expect(req).toMatchObject({ client_id: draft.id, expected_profile_key: "reader" });
    }
    expect(client.updateAnnotation).not.toHaveBeenCalled();
    expect(data.size).toBe(0);
  });

  it("never publishes text deleted before first sync", async () => {
    client.createAnnotation.mockRejectedValueOnce(offline);
    const draft = (await createNote(owner, "book", { ...request, note_markdown: "private" }))!;
    client.listAnnotations.mockResolvedValue({ annotations: [] });
    await changeNote(owner, draft, null);
    await replayAnnotations();
    expect(client.createAnnotation).toHaveBeenCalledTimes(1);
    expect(client.deleteAnnotation).not.toHaveBeenCalled();
    expect(data.size).toBe(0);
  });

  it("does not patch a lost highlight or clear its draft after a profile switch", async () => {
    client.createAnnotation.mockRejectedValueOnce(offline);
    const draft = (await createNote(owner, "book", request))!;
    client.createAnnotation.mockImplementationOnce(async () => {
      controller.abort();
      session.target = null;
      return draft;
    });
    await changeNote(owner, draft, "Private");
    await replayAnnotations();
    expect(client.updateAnnotation).not.toHaveBeenCalled();
    expect(pendingAnnotations(owner)[0]?.value.note_markdown).toBe("Private");
    session.target = { ...owner, signal: new AbortController().signal };
    client.createAnnotation.mockResolvedValueOnce({ ...draft, created_at: original.created_at });
    client.updateAnnotation.mockResolvedValueOnce({ ...draft, note_markdown: "Private" });
    await replayAnnotations();
    expect(client.updateAnnotation).toHaveBeenCalledWith(draft.id, expect.objectContaining({
      expected_updated_at: original.created_at, note_markdown: "Private",
    }));
    expect(data.size).toBe(0);
  });

  it("retains a conflicting draft if a fresh read fails", async () => {
    client.updateAnnotation.mockRejectedValueOnce({ status: 409 });
    await changeNote(owner, original, "Draft");
    const entry = pendingAnnotations(owner)[0]!;
    expect(entry.conflict).toBe(true);
    client.listAnnotations.mockRejectedValueOnce(offline);
    await expect(restoreSyncedNote(owner, entry)).rejects.toThrow("Network");
    await replayAnnotations();
    expect(client.updateAnnotation).toHaveBeenCalledTimes(1);
    expect(pendingAnnotations(owner)[0]).toEqual(entry);
  });

  it("does not promise a local copy if storage is full, and can still save online", async () => {
    localStorage.setItem = () => { throw new Error("quota"); };
    client.updateAnnotation.mockRejectedValueOnce(offline).mockResolvedValueOnce(original);
    await expect(changeNote(owner, original, "Draft")).rejects.toThrow("Free up space");
    expect(await changeNote(owner, original, "Original")).toEqual(original);
  });

  it("uses the acknowledged revision for an edit made during a retry", async () => {
    let finish!: (row: AnnotationDto) => void;
    const first = { ...original, note_markdown: "First", updated_at: "2026-12-22T04:00:01.123789Z" };
    client.updateAnnotation.mockRejectedValueOnce(offline)
      .mockReturnValueOnce(new Promise<AnnotationDto>((resolve) => { finish = resolve; }))
      .mockResolvedValueOnce({ ...first, note_markdown: "Second" });
    const queued = (await changeNote(owner, original, "First"))!;
    const replay = replayAnnotations();
    await changeNote(owner, queued, "Second");
    finish(first);
    await replay;
    await replayAnnotations();
    expect(client.updateAnnotation).toHaveBeenLastCalledWith(original.id, expect.objectContaining({
      expected_updated_at: first.updated_at, note_markdown: "Second",
    }));
    expect(data.size).toBe(0);
  });
});
