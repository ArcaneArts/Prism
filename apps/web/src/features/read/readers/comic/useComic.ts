import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ComicManifestResponse, MediaItemSummaryDto } from "@prism/api-client";
import {
  EncryptedS3RangeReader,
  encryptedRangeSource,
  httpRangeSource,
  ZipComic,
  type RangeSource,
} from "@prism/player";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";
import { saveProgress } from "../../../../lib/progressSync";
import { comicManifest, openSession } from "../../../../lib/downloads";
import { readerFetch } from "../../../../lib/linkRenewal";
import { canDecrypt } from "../../../../lib/localCrypto";

export { comicViews, type ComicView } from "./comicViews";

const KEEP_AROUND = 8;

/**
 * Loads a comic: the manifest, then either a CBZ read by range (worker stream, direct S3, or
 * encrypted direct S3 decrypted in the browser) or page images the worker extracts (CBR, CB7).
 * Restores and saves the page through reading progress and counts pages toward reading goals.
 */
export function useComic(book: MediaItemSummaryDto) {
  const workerId = useAuthStore((s) => s.workerId);
  const [manifest, setManifest] = useState<ComicManifestResponse | null>(null);
  const [delivery, setDelivery] = useState("");
  const [cloudDownload, setCloudDownload] = useState(false);
  const [rangeStats, setRangeStats] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [failed, setFailed] = useState<Record<number, boolean>>({});
  const [page, setPage] = useState(0);
  const [urls, setUrls] = useState<Record<number, string>>({});
  const [wide, setWide] = useState<Record<number, boolean>>({});
  const readPage = useRef<((index: number) => Promise<Blob>) | null>(null);
  const counter = useRef<{ fetchCount: number } | null>(null);
  const objectUrls = useRef(new Map<number, string>());
  const inflight = useRef(new Set<number>());
  const session = useReadingSession(book.id);
  const visited = useRef(new Set<number>());
  const savedPage = useRef(Math.max(0, (book.progress?.ebook_locator?.page_number ?? 1) - 1));

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const owned = objectUrls.current;
    setError(null);
    setFailed({});
    void (async () => {
      try {
        const m = await comicManifest(book.id);
        if (signal.aborted) return;
        if (m.delivery === "client_ranged") {
          const sess = m.localSession ?? await openSession({
            item_id: book.id,
            media_file_id: m.media_file_id,
            start_position_ms: null,
            audio_stream_index: null,
            subtitle_stream_index: null,
            capabilities: { video_codecs: [], audio_codecs: [], containers: ["cbz"], supports_s3_direct_decrypt: canDecrypt(), max_bitrate_bps: null },
          });
          if (signal.aborted) return;
          let src: RangeSource;
          if (sess.delivery === "s3_direct" && sess.decryption) {
            setDelivery(m.localSession ? "Downloaded ZIP" : "Direct Encrypted S3 (Ranged Zip)");
            const platform = window.__PRISM_PLATFORM__;
            if (platform?.resolveEncryptedStreamUrl) {
              const localUrl = await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/zip", signal);
              src = await httpRangeSource(localUrl, {}, undefined, signal);
            } else {
              const reader = new EncryptedS3RangeReader(sess.stream_url, sess.decryption, readerFetch(sess));
              counter.current = reader;
              src = encryptedRangeSource(reader);
            }
          } else {
            setDelivery(sess.delivery === "s3_direct" ? "Direct S3 (Ranged Zip)" : "Worker Stream (Ranged Zip)");
            setCloudDownload(sess.cloud_download ?? false);
            src = await httpRangeSource(sess.stream_url, {}, readerFetch(sess), signal, sess.cloud_download);
          }
          const zip = await ZipComic.open(
            { length: src.length, readRange: (begin, end) => src.readRange(begin, end, signal) },
            m.pages.map((p) => p.name),
          );
          if (signal.aborted) return;
          readPage.current = (index) => zip.page(index);
        } else {
          setDelivery("Worker Pages");
          readPage.current = (index) => prismClient.getComicPage(m, index, signal);
        }
        const saved = m.progress_page ?? savedPage.current;
        setPage(Math.min(Math.max(0, saved), Math.max(0, m.pages.length - 1)));
        setWide(Object.fromEntries(m.pages.filter((p) => p.double_page).map((p) => [p.index, true])));
        setManifest(m);
      } catch {
        if (signal.aborted) return;
        setError("Couldn’t open the comic. Check file access and your connection, then try again.");
      }
    })();
    return () => {
      controller.abort();
      for (const u of owned.values()) URL.revokeObjectURL(u);
      owned.clear();
      readPage.current = null;
    };
  }, [book.id, workerId, attempt]);

  /** Starts loading a page's image if it isn't loaded or loading. */
  const load = useCallback(
    (index: number) => {
      const read = readPage.current;
      if (!manifest || !read || index < 0 || index >= manifest.pages.length) return;
      if (objectUrls.current.has(index) || inflight.current.has(index)) return;
      inflight.current.add(index);
      setFailed((f) => (f[index] ? { ...f, [index]: false } : f));
      read(index)
        .then((blob) => {
          if (readPage.current !== read) return;
          const url = URL.createObjectURL(blob);
          objectUrls.current.set(index, url);
          setUrls((u) => ({ ...u, [index]: url }));
          if (counter.current) setRangeStats(`${counter.current.fetchCount} S3 range req(s)`);
        })
        .catch(() => {
          // Only this page is missing. A failed read-ahead is tried again when its page comes up.
          if (readPage.current === read) setFailed((f) => ({ ...f, [index]: true }));
        })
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

  const retry = () => setAttempt((n) => n + 1);
  return { manifest, delivery, cloudDownload, rangeStats, error, retry, failed, page, setPage, urls, load, evict, markWide, isWide, count, notePagesShown };
}
