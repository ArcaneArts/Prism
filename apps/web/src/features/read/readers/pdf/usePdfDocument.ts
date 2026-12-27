import { useCallback, useEffect, useRef, useState } from "react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { EncryptedS3RangeReader, encryptedRangeSource, httpRangeSource } from "@prism/player";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";
import { openRangedPdf, pdfjsLib, type PdfLoad } from "./pdfjs";
import { openSession } from "../../../../lib/downloads";
import { readerFetch } from "../../../../lib/linkRenewal";
import { canDecrypt } from "../../../../lib/localCrypto";

/**
 * Opens a PDF through the playback session (worker stream, direct S3, or encrypted direct S3 read
 * by range and decrypted in the browser), tracks the page and counts newly seen pages toward reading goals.
 */
export function usePdfDocument(book: MediaItemSummaryDto, twoPageSpread: boolean) {
  const workerId = useAuthStore((s) => s.workerId);
  const [doc, setDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [pageNumber, setPageNumber] = useState<number>(Math.max(1, book.progress?.ebook_locator?.page_number ?? 1));
  const [numPages, setNumPages] = useState(0);
  const [delivery, setDelivery] = useState("");
  const [cloudDownload, setCloudDownload] = useState(false);
  const [rangeStats, setRangeStats] = useState("");
  const [error, setError] = useState<string | null>(null);
  const session = useReadingSession(book.id);
  const visitedPages = useRef<Set<number>>(new Set());

  const pageFailed = useCallback(() => {
    setError("Couldn’t display this page. Check the file or your connection and try again.");
  }, []);

  useEffect(() => {
    setDoc(null);
    setNumPages(0);
    if (error) return;
    setDelivery("");
    setRangeStats("");
    const controller = new AbortController();
    const { signal } = controller;
    const rangeFailed = () => {
      if (signal.aborted) return;
      controller.abort();
      setError("Couldn’t read the PDF from storage. Check your connection and try again.");
    };
    let activeTask: PdfLoad | null = null;
    void (async () => {
      try {
        const sess = await openSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: { video_codecs: [], audio_codecs: [], containers: ["pdf"], supports_s3_direct_decrypt: canDecrypt(), max_bitrate_bps: null },
        });
        if (signal.aborted) return;

        let task: PdfLoad;
        let rangeReader: EncryptedS3RangeReader | null = null;
        if (sess.delivery === "s3_direct" && sess.decryption) {
          setDelivery("Direct Encrypted S3 (Progressive Range)");
          const platform = window.__PRISM_PLATFORM__;
          if (platform?.resolveEncryptedStreamUrl) {
            const localUrl = await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/pdf", signal);
            if (signal.aborted) return;
            task = pdfjsLib.getDocument({ url: localUrl, rangeChunkSize: 65536, disableAutoFetch: true, disableStream: true });
          } else {
            // pdf.js keeps the ranges it has parsed. Bound the second copy used for decryption.
            rangeReader = new EncryptedS3RangeReader(sess.stream_url, sess.decryption, readerFetch(sess), {
              maxCachedChunks: Math.max(1, Math.floor((2 * 1024 * 1024) / sess.decryption.chunk_size_bytes)),
            });
            task = openRangedPdf(encryptedRangeSource(rangeReader), signal, rangeFailed);
          }
        } else {
          setDelivery(sess.delivery === "s3_direct" ? "Direct S3" : "Worker Stream");
          setCloudDownload(sess.cloud_download ?? false);
          const source = await httpRangeSource(sess.stream_url, {}, readerFetch(sess), signal, sess.cloud_download);
          if (signal.aborted) return;
          task = openRangedPdf(source, signal, rangeFailed);
        }

        activeTask = task;
        const loaded = await task.promise;
        if (signal.aborted) return;
        if (rangeReader) setRangeStats(`${rangeReader.fetchCount} S3 range req(s)`);
        setPageNumber((page) => Math.min(page, loaded.numPages));
        setDoc(loaded);
        setNumPages(loaded.numPages);
      } catch (err) {
        if (signal.aborted) return;
        // pdf.js and storage errors may include signed URLs or worker tokens.
        if (err instanceof pdfjsLib.PasswordException) setError("This PDF needs a password.");
        else if (err instanceof pdfjsLib.InvalidPDFException) setError("This file isn’t a valid PDF.");
        else setError("Couldn’t open the PDF. Check file access and your connection, then try again.");
      }
    })();
    return () => {
      controller.abort();
      if (activeTask) void activeTask.destroy().catch(() => undefined);
    };
  }, [book.id, workerId, error]);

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

  return {
    doc, pageNumber, setPageNumber, numPages: error ? 0 : numPages, delivery, cloudDownload, rangeStats,
    error, pageFailed, retry: () => setError(null),
  };
}
