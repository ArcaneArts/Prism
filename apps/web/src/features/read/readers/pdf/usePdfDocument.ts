import { useEffect, useRef, useState } from "react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { cacheFileDecryptionKey, EncryptedS3RangeReader, encryptedRangeSource, httpRangeSource } from "@prism/player";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";
import { pdfjsLib, PrismPdfRangeTransport } from "./pdfjs";
import { readerFetch } from "../../../../lib/linkRenewal";
import { saveProgress } from "../../../../lib/progressSync";

/**
 * Opens a PDF through the playback session (worker stream, direct S3, or encrypted direct S3 read
 * by range and decrypted in the browser), tracks the page (restored from saved progress), saves
 * progress on every page change, and counts newly seen pages toward reading goals.
 */
export function usePdfDocument(book: MediaItemSummaryDto, twoPageSpread: boolean) {
  const { accessToken, workerId } = useAuthStore();
  const [doc, setDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [pageNumber, setPageNumber] = useState<number>(Math.max(1, book.progress?.ebook_locator?.page_number ?? 1));
  const [numPages, setNumPages] = useState(0);
  const [delivery, setDelivery] = useState("");
  const [rangeStats, setRangeStats] = useState("");
  const [error, setError] = useState<string | null>(null);
  const session = useReadingSession(book.id);
  const visitedPages = useRef<Set<number>>(new Set());

  useEffect(() => {
    let cancelled = false;
    let activeTask: pdfjsLib.PDFDocumentLoadingTask | null = null;
    void (async () => {
      try {
        const sess = await prismClient.createPlaybackSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: { video_codecs: [], audio_codecs: [], containers: ["pdf"], supports_s3_direct_decrypt: true, max_bitrate_bps: null },
        });
        if (cancelled) return;

        let task: pdfjsLib.PDFDocumentLoadingTask;
        let rangeReader: EncryptedS3RangeReader | null = null;
        if (sess.delivery === "s3_direct" && sess.decryption) {
          if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
          setDelivery("Direct Encrypted S3 (Progressive Range)");
          const platform = window.__PRISM_PLATFORM__;
          if (platform?.resolveEncryptedStreamUrl) {
            const localUrl = await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/pdf");
            task = pdfjsLib.getDocument({ url: localUrl, rangeChunkSize: 65536, disableAutoFetch: true, disableStream: true });
          } else {
            rangeReader = new EncryptedS3RangeReader(sess.stream_url, sess.decryption, readerFetch(sess));
            const transport = new PrismPdfRangeTransport(encryptedRangeSource(rangeReader));
            const chunk = Math.min(65536, Math.max(256, Math.floor(rangeReader.plaintextLength / 2)));
            task = pdfjsLib.getDocument({ range: transport, rangeChunkSize: chunk, disableAutoFetch: true, disableStream: true });
          }
        } else if (sess.delivery === "s3_direct") {
          setDelivery("Direct S3");
          // Read through a renewing link: a book left open outlives the first one.
          const source = await httpRangeSource(sess.stream_url, {}, readerFetch(sess));
          if (cancelled) return;
          const chunk = Math.min(65536, Math.max(256, Math.floor(source.length / 2)));
          task = pdfjsLib.getDocument({ range: new PrismPdfRangeTransport(source), rangeChunkSize: chunk, disableAutoFetch: true, disableStream: true });
        } else {
          setDelivery("Worker Stream");
          const url = `${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          task = pdfjsLib.getDocument({ url, rangeChunkSize: 65536, disableAutoFetch: true });
        }

        activeTask = task;
        const loaded = await task.promise;
        if (cancelled) {
          await task.destroy();
          return;
        }
        if (rangeReader) setRangeStats(`${rangeReader.fetchCount} S3 range req(s)`);
        setDoc(loaded);
        setNumPages(loaded.numPages);
      } catch (err) {
        console.error("PDF reader load error:", err);
        if (!cancelled) setError(err instanceof Error ? err.message : "Failed to load PDF");
      }
    })();
    return () => {
      cancelled = true;
      if (activeTask) void activeTask.destroy();
    };
  }, [book.id, accessToken, workerId]);

  // Reading-session accounting: each newly visited page counts once; the last page completes.
  useEffect(() => {
    if (numPages === 0) return;
    const shown = twoPageSpread ? [pageNumber, pageNumber + 1] : [pageNumber];
    const first = visitedPages.current.size === 0;
    for (const p of shown) {
      if (p > numPages || visitedPages.current.has(p)) continue;
      visitedPages.current.add(p);
      if (!first) session.addPages(1);
    }
    if (!first && shown.some((p) => p >= numPages)) session.markCompleted();
  }, [pageNumber, numPages, twoPageSpread, session]);

  // Persist page progress
  useEffect(() => {
    if (!doc || numPages === 0) return;
    const pct = pageNumber / numPages;
    saveProgress(book.id, {
      position_ms: 0,
      percent_complete: pct,
      playback_rate: 1.0,
      completed: pageNumber >= numPages,
      selected_audio_stream: null,
      selected_subtitle_stream: null,
      ebook_locator: { cfi: null, page_number: pageNumber, total_pages: numPages, scroll_pct: pct },
    });
  }, [doc, pageNumber, numPages, book.id]);

  return { doc, pageNumber, setPageNumber, numPages, delivery, rangeStats, error };
}
