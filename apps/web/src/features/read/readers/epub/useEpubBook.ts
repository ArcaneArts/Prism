import { useEffect, useRef, useState } from "react";
import type { MediaItemSummaryDto, PlaybackSessionResponse } from "@prism/api-client";
import {
  cfiSpineStep, decryptAllWebCrypto, fetchBytes, fetchCiphertext, parseEpubArchive, type ParsedEpubBook,
} from "@prism/player";
import { openSession } from "../../../../lib/downloads";
import { readerFetch } from "../../../../lib/linkRenewal";
import { canDecrypt } from "../../../../lib/localCrypto";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";

/** Fetch the EPUB bytes the way the playback session says: worker stream, direct S3, or encrypted direct S3. */
async function fetchEpubBytes(sess: PlaybackSessionResponse, signal: AbortSignal): Promise<Uint8Array> {
  const fetchFile = readerFetch(sess);
  if (sess.delivery !== "s3_direct" || !sess.decryption) {
    return (await fetchBytes({ fetch: fetchFile, url: sess.stream_url, signal, cloudDownload: sess.cloud_download })).data;
  }
  const platform = window.__PRISM_PLATFORM__;
  if (platform?.resolveEncryptedStreamUrl) {
    const localUrl = await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/epub+zip", signal);
    return (await fetchBytes({ fetch: (url, init) => fetch(url, init), url: localUrl, signal })).data;
  }
  // Browser: fetch the ciphertext straight from S3 and decrypt it here (0 worker media bytes).
  const ciphertext = await fetchCiphertext({
    fetch: fetchFile, url: sess.stream_url, length: sess.decryption.ciphertext_size_bytes, signal,
  });
  return decryptAllWebCrypto(sess.decryption, ciphertext);
}

/**
 * Loads and parses an EPUB, tracks the current chapter (restored from the saved CFI), saves
 * progress on every chapter change, and counts finished chapters as pages read for goals.
 */
export function useEpubBook(book: MediaItemSummaryDto) {
  const workerId = useAuthStore((s) => s.workerId);
  const [parsed, setParsed] = useState<ParsedEpubBook | null>(null);
  const [chapterIdx, setChapterIdx] = useState<number>(Math.max(0, (book.progress?.ebook_locator?.page_number ?? 1) - 1));
  const [delivery, setDelivery] = useState("");
  const [cloudDownload, setCloudDownload] = useState(false);
  const [error, setError] = useState<{ message: string; retry: boolean } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { addPages, markCompleted } = useReadingSession(book.id);
  const counted = useRef(new Set<number>());
  const prevChapterRef = useRef<number | null>(null);
  // BookReader keys this component by book. Later syncs must not move the open reader.
  const initial = useRef(book.progress?.ebook_locator);
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    setError(null);
    setParsed(null);
    void (async () => {
      let bytes: Uint8Array | undefined;
      try {
        const sess = await openSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: { video_codecs: [], audio_codecs: [], containers: ["epub"], supports_s3_direct_decrypt: canDecrypt(), max_bitrate_bps: null },
        });
        if (signal.aborted) return;
        setDelivery(sess.delivery === "s3_direct" ? (sess.decryption ? "Direct Encrypted S3" : "Direct S3") : "Worker Stream");
        setCloudDownload(sess.cloud_download ?? false);
        bytes = await fetchEpubBytes(sess, signal);
        if (signal.aborted) return;
        const unpacked = parseEpubArchive(bytes);
        setParsed(unpacked);
        const savedCfi = initial.current?.cfi;
        let startIdx = Math.max(0, Math.min(unpacked.chapters.length - 1, (initial.current?.page_number ?? 1) - 1));
        if (savedCfi) {
          const idx = unpacked.chapters.findIndex((c) => cfiSpineStep(c.cfi) === cfiSpineStep(savedCfi));
          if (idx >= 0) startIdx = idx;
        } else if (!initial.current?.page_number) {
          // If the opening spine document is completely empty (no text and no rendered image),
          // advance to the first readable chapter so the reader never opens on a blank page.
          const firstReadable = unpacked.chapters.findIndex(
            (c) => c.page || c.plainText.length > 0 || /<(?:img|image)\b[^>]+data:/i.test(c.html),
          );
          if (firstReadable >= 0) startIdx = firstReadable;
        }
        setChapterIdx(startIdx);
      } catch (err) {
        if (signal.aborted) return;
        // Once the file is here the problem is in the book itself, and the parser says what it is.
        if (bytes) setError({ message: err instanceof Error ? err.message : "This file isn’t a valid EPUB.", retry: false });
        else setError({ message: "Couldn’t open the book. Check file access and your connection, then try again.", retry: true });
      }
    })();
    return () => controller.abort();
  }, [book.id, workerId, attempt]);

  // Count each finished page once. Jumping over several chapters doesn't read them.
  useEffect(() => {
    if (!parsed) return;
    const prev = prevChapterRef.current;
    prevChapterRef.current = chapterIdx;
    if (prev === null || chapterIdx <= prev) return;
    const count = (index: number) => {
      const chapter = parsed.chapters[index];
      if (!chapter || counted.current.has(index)) return;
      counted.current.add(index);
      addPages(chapter.page ? 1 : Math.max(1, Math.round(chapter.plainText.length / 1800)));
    };
    count(prev);
    if (chapterIdx + 1 === parsed.chapters.length) {
      count(chapterIdx);
      markCompleted();
    }
  }, [chapterIdx, parsed, addPages, markCompleted]);

  return { parsed, chapterIdx, setChapterIdx, delivery, cloudDownload, error, retry: () => setAttempt((n) => n + 1), chapter: parsed?.chapters[chapterIdx] ?? null };
}
