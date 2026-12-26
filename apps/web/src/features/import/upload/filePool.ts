interface Turn {
  start: () => void;
  drop: () => void;
}

/** Gives the file's slot to the next one until `decision` settles, then waits for a free slot unless `stop` aborts. */
export type Pause = <Result>(decision: Promise<Result>, stop: AbortSignal) => Promise<Result>;

export function filePool(limit: number) {
  const waiting = new Map<string, Turn>();
  /** Files that had a slot before go ahead of the ones that didn't start yet. */
  const returning = new Set<Turn>();
  let running = 0;

  function next(): Turn | undefined {
    for (const turn of returning) {
      returning.delete(turn);
      return turn;
    }
    for (const [id, turn] of waiting) {
      waiting.delete(id);
      return turn;
    }
  }

  function fill() {
    while (running < limit) {
      const turn = next();
      if (!turn) return;
      running++;
      turn.start();
    }
  }

  function takeSlot() {
    let held = true;
    const release = () => {
      if (!held) return;
      held = false;
      running--;
      fill();
    };
    const pause: Pause = async (decision, stop) => {
      release();
      const result = await decision;
      if (stop.aborted) return result;
      await new Promise<void>((resolve) => {
        const turn = {
          start: () => {
            held = true;
            resolve();
          },
          drop: resolve,
        };
        returning.add(turn);
        stop.addEventListener("abort", () => {
          if (returning.delete(turn)) resolve();
        }, { once: true });
        fill();
      });
      return result;
    };
    return { pause, release };
  }

  return {
    async run<Entry extends { id: string }>(entries: Entry[], process: (entry: Entry, pause: Pause) => Promise<void>) {
      const files = entries.map(entry => new Promise<void>((resolve, reject) => {
        waiting.set(entry.id, {
          drop: resolve,
          start: () => {
            const slot = takeSlot();
            process(entry, slot.pause).then(
              () => {
                slot.release();
                resolve();
              },
              (error: unknown) => {
                slot.release();
                reject(error);
              },
            );
          },
        });
      }));
      fill();
      await Promise.all(files);
    },
    remove(id: string) {
      waiting.get(id)?.drop();
      waiting.delete(id);
    },
    clear() {
      for (const turn of [...returning, ...waiting.values()]) turn.drop();
      returning.clear();
      waiting.clear();
    },
  };
}
