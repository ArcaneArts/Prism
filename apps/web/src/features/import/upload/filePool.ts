export function filePool(limit: number) {
  const waiting = new Map<string, () => Promise<void>>();
  const running = new Set<Promise<void>>();

  async function drain() {
    for (const [id, work] of waiting) {
      waiting.delete(id);
      await work();
    }
  }

  return {
    async run<Entry extends { id: string }>(entries: Entry[], process: (entry: Entry) => Promise<void>) {
      for (const entry of entries) waiting.set(entry.id, () => process(entry));
      while (waiting.size) {
        while (waiting.size && running.size < limit) {
          const worker = drain().finally(() => running.delete(worker));
          running.add(worker);
        }
        await Promise.all(running);
      }
    },
    remove: (id: string) => waiting.delete(id),
    clear: () => waiting.clear(),
  };
}
