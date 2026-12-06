import { lazy, type ComponentType, type LazyExoticComponent } from "react";

const RELOADED_KEY = "prism.chunk-reload";

/**
 * `React.lazy` for a named export, plus `preload()` to fetch the chunk ahead of first use. The heavy screens (video player, book readers, Admin, TV) load
 * on first use instead of with the app. A tab left open across a worker upgrade asks for chunk
 * names the new build doesn't have; the first such failure reloads the page to pick up the new
 * build, and a second one throws as usual.
 */
export function lazyNamed<M extends Record<K, ComponentType<any>>, K extends keyof M>(
  load: () => Promise<M>,
  name: K,
): LazyExoticComponent<M[K]> & { preload: () => void } {
  const component = lazy<M[K]>(async () => {
    try {
      const mod = await load();
      try {
        sessionStorage.removeItem(RELOADED_KEY);
      } catch {
        // Storage can be blocked; the reload guard is best effort.
      }
      return { default: mod[name] };
    } catch (error) {
      let reloaded = true;
      try {
        reloaded = sessionStorage.getItem(RELOADED_KEY) === "1";
        if (!reloaded) sessionStorage.setItem(RELOADED_KEY, "1");
      } catch {
        // Without storage, don't risk a reload loop.
      }
      if (!reloaded) {
        window.location.reload();
        return new Promise<never>(() => {});
      }
      throw error;
    }
  });
  // A failed preload is retried (and reported) by the real render.
  const preload = () => void load().catch(() => {});
  return Object.assign(component, { preload });
}
