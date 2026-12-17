import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ComicManifestResponse, MediaItemSummaryDto } from "@prism/api-client";
import {
  cacheFileDecryptionKey,
  EncryptedS3RangeReader,
  encryptedRangeSource,
  httpRangeSource,
  ZipComic,
  type RangeSource,
} from "@prism/player";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";
import { saveProgress } from "../../../../lib/progressSync";
import { readerFetch } from "../../../../lib/linkRenewal";

export { comicViews, type ComicView } from "./comicViews";

const KEEP_AROUND = 8;

/**
 * Loads a comic: the manifest, then either a CBZ read by range (worker stream, direct S3, or
 * encrypted direct S3 decrypted in the browser) or page images the worker extracts (CBR, CB7).
 * Restores and saves the page through reading progress and counts pages toward reading goals.
 */
export function useComic(book: MediaItemSummaryDto) {
  const { accessToken, workerId } = useAuthStore();
  const [manifest, setManifest] = useState<ComicManifestResponse | null>(null);
  const [delivery, setDelivery] = useState("");
  const [rangeStats, setRangeStats] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [page, setPage] = useState(0);
  const [urls, setUrls] = useState<Record<number, string>>({});
  const [wide, setWide] = useState<Record<number, boolean>>({});
  const zip = useRef<ZipComic | null>(null);
  const counter = useRef<{ fetchCount: number } | null>(null);
  const objectUrls = useRef(new Map<number, string>());
  const inflight = useRef(new Set<number>());
  const tokenRef = useRef(accessToken);
  tokenRef.current = accessToken;
  const session = useReadingSession(book.id);
  const visited = useRef(new Set<number>());
  const savedPage = useRef(Math.max(0, (book.progress?.ebook_locator?.page_number ?? 1) - 1));

  useEffect(() => {
    let cancelled = false;
    const owned = objectUrls.current;
    void (async () => {
      try {
        const m = await prismClient.getComicManifest(book.id);
        if (cancelled) return;
        if (m.delivery === "client_ranged") {
          const sess = await prismClient.createPlaybackSession({
            item_id: book.id,
            media_file_id: m.media_file_id,
            start_position_ms: null,
            audio_stream_index: null,
            subtitle_stream_index: null,
            capabilities: { video_codecs: [], audio_codecs: [], containers: ["cbz"], supports_s3_direct_decrypt: true, max_bitrate_bps: null },
          });
          if (cancelled) return;
          let src: RangeSource;
          if (sess.delivery === "s3_direct" && sess.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
            setDelivery("Direct Encrypted S3 (Ranged Zip)");
            const platform = window.__PRISM_PLATFORM__;
            if (platform?.resolveEncryptedStreamUrl) {
              src = await httpRangeSource(await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/zip"));
            } else {
              const reader = new EncryptedS3RangeReader(sess.stream_url, sess.decryption, readerFetch(sess));
              counter.current = reader;
              src = encryptedRangeSource(reader);
            }
          } else if (sess.delivery === "s3_direct") {
            setDelivery("Direct S3 (Ranged Zip)");
            src = await httpRangeSource(sess.stream_url, {}, readerFetch(sess));
          } else {
            setDelivery("Worker Stream (Ranged Zip)");
            src = await httpRangeSource(`${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(tokenRef.current ?? "")}`);
          }
          const opened = await ZipComic.open(
            src,
            m.pages.map((p) => p.name),
          );
          if (cancelled) return;
          zip.current = opened;
        } else {
          setDelivery("Worker Pages");
        }
        const saved = m.progress_page ?? savedPage.current;
        setPage(Math.min(Math.max(0, saved), Math.max(0, m.pages.length - 1)));
        setWide(Object.fromEntries(m.pages.filter((p) => p.double_page).map((p) => [p.index, true])));
        setManifest(m);
      } catch (err) {
        console.error("Comic reader load error:", err);
        if (!cancelled) setError(err instanceof Error ? err.message : "Couldn't open this comic");
      }
    })();
    return () => {
      cancelled = true;
      for (const u of owned.values()) URL.revokeObjectURL(u);
      owned.clear();
      zip.current = null;
    };
  }, [book.id, workerId]);

  /** Starts loading a page's image if it isn't loaded or loading. */
  const load = useCallback(
    (index: number) => {
      const m = manifest;
      if (!m || index < 0 || index >= m.pages.length || inflight.current.has(index)) return;
      if (m.delivery !== "client_ranged") {
        const url = `${prismClient.absoluteUrl(m.page_url_template.replace("{index}", String(index)))}?token=${encodeURIComponent(tokenRef.current ?? "")}`;
        setUrls((u) => (u[index] ? u : { ...u, [index]: url }));
        return;
      }
      if (objectUrls.current.has(index) || !zip.current) return;
      inflight.current.add(index);
      zip.current
        .page(index)
        .then((blob) => {
          const url = URL.createObjectURL(blob);
          objectUrls.current.set(index, url);
          setUrls((u) => ({ ...u, [index]: url }));
          if (counter.current) setRangeStats(`${counter.current.fetchCount} S3 range req(s)`);
        })
        .catch((err: unknown) => setError(err instanceof Error ? err.message : `Couldn't read page ${index + 1}`))
        .finally(() => inflight.current.delete(index));
    },
    [manifest],
  );

  /** Frees decoded pages far from the reader so a long comic doesn't pile up in memory. */
  const evict = useCallback((around: number) => {
    const gone: number[] = [];
    for (const [i, url] of objectUrls.current) {
      if (Math.abs(i - around) > KEEP_AROUND) {
        URL.revokeObjectURL(url);
        objectUrls.current.delete(i);
        gone.push(i);
      }
    }
    if (gone.length) {
      setUrls((u) => {
        const next = { ...u };
        for (const i of gone) delete next[i];
        return next;
      });
    }
  }, []);

  /** An image turned out wider than tall: show it alone in spreads. */
  const markWide = useCallback((index: number) => setWide((w) => (w[index] ? w : { ...w, [index]: true })), []);

  const count = manifest?.pages.length ?? 0;

  // Reading-session accounting: each newly seen page counts once; the last page completes.
  const notePagesShown = useCallback(
    (shown: number[]) => {
      if (count === 0) return;
      const first = visited.current.size === 0;
      for (const p of shown) {
        if (visited.current.has(p)) continue;
        visited.current.add(p);
        if (!first) session.addPages(1);
      }
      if (!first && shown.includes(count - 1)) session.markCompleted();
    },
    [count, session],
  );

  // Save the page (1-based) whenever it changes.
  useEffect(() => {
    if (!manifest || count === 0) return;
    const pageNumber = page + 1;
    const pct = pageNumber / count;
    saveProgress(book.id, {
      position_ms: 0,
      percent_complete: pct,
      playback_rate: 1.0,
      completed: pageNumber >= count,
      selected_audio_stream: null,
      selected_subtitle_stream: null,
      ebook_locator: { cfi: null, page_number: pageNumber, total_pages: count, scroll_pct: pct },
    });
  }, [manifest, page, count, book.id]);

  const isWide = useMemo(() => (i: number) => Boolean(wide[i]), [wide]);

  return { manifest, delivery, rangeStats, error, page, setPage, urls, load, evict, markWide, isWide, count, notePagesShown };
}
