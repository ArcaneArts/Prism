import { useEffect, useRef, useState } from "react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { decryptAllWebCrypto, parseEpubArchive, type ParsedEpubBook } from "@prism/player";
import { prismClient, useAuthStore } from "../../../../lib/store";
import { useReadingSession } from "../../../../lib/useReadingSession";
import { saveProgress } from "../../../../lib/progressSync";

/** Fetch the EPUB bytes the way the playback session says: worker stream, direct S3, or encrypted direct S3. */
async function fetchEpubBytes(
  sess: Awaited<ReturnType<typeof prismClient.createPlaybackSession>>,
  accessToken: string | null,
): Promise<Uint8Array> {
  if (sess.delivery !== "s3_direct") {
    const url = prismClient.workerStreamUrl(sess, accessToken);
    const r = await fetch(url);
    if (!r.ok) throw new Error(`EPUB fetch failed (${r.status})`);
    return new Uint8Array(await r.arrayBuffer());
  }
  if (!sess.decryption) {
    const r = await fetch(sess.stream_url);
    if (!r.ok) throw new Error(`Direct S3 EPUB fetch failed (${r.status})`);
    return new Uint8Array(await r.arrayBuffer());
  }
  const platform = window.__PRISM_PLATFORM__;
  if (platform?.resolveEncryptedStreamUrl) {
    const localUrl = await platform.resolveEncryptedStreamUrl(sess.stream_url, sess.decryption, "application/epub+zip");
    const r = await fetch(localUrl);
    if (!r.ok) throw new Error(`Encrypted EPUB decryptor fetch failed (${r.status})`);
    return new Uint8Array(await r.arrayBuffer());
  }
  // Browser: fetch the ciphertext straight from S3 and decrypt it here (0 worker media bytes).
  const r = await fetch(sess.stream_url);
  if (!r.ok) throw new Error(`Direct S3 EPUB fetch failed (${r.status})`);
  return decryptAllWebCrypto(sess.decryption, new Uint8Array(await r.arrayBuffer()));
}

/**
 * Loads and parses an EPUB, tracks the current chapter (restored from the saved CFI), saves
 * progress on every chapter change, and counts finished chapters as pages read for goals.
 */
export function useEpubBook(book: MediaItemSummaryDto) {
  const { accessToken, workerId } = useAuthStore();
  const [parsed, setParsed] = useState<ParsedEpubBook | null>(null);
  const [chapterIdx, setChapterIdx] = useState<number>(Math.max(0, (book.progress?.ebook_locator?.page_number ?? 1) - 1));
  const [delivery, setDelivery] = useState("");
  const [error, setError] = useState<string | null>(null);
  const { addPages, markCompleted } = useReadingSession(book.id);
  const counted = useRef(new Set<number>());
  const prevChapterRef = useRef<number | null>(null);
  // Capture the saved CFI once when the book opens: saving progress later updates `book.progress`
  // via query invalidation and must NOT re-fetch/re-parse the EPUB or reset the reader's position.
  const initialCfiRef = useRef<string | null | undefined>(book.progress?.ebook_locator?.cfi);
  const initialPageRef = useRef<number | null | undefined>(book.progress?.ebook_locator?.page_number);

  useEffect(() => {
    initialCfiRef.current = book.progress?.ebook_locator?.cfi;
    initialPageRef.current = book.progress?.ebook_locator?.page_number;
    // Only reset initial resume refs when switching to a different book.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [book.id]);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    setParsed(null);
    void (async () => {
      try {
        const sess = await prismClient.createPlaybackSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: { video_codecs: [], audio_codecs: [], containers: ["epub"], supports_s3_direct_decrypt: true, max_bitrate_bps: null },
        });
        if (cancelled) return;
        setDelivery(sess.delivery === "s3_direct" ? (sess.decryption ? "Direct Encrypted S3" : "Direct S3") : "Worker Stream");
        const bytes = await fetchEpubBytes(sess, accessToken);
        if (cancelled) return;
        const unpacked = parseEpubArchive(bytes);
        setParsed(unpacked);
        const savedCfi = initialCfiRef.current;
        let startIdx = Math.max(0, Math.min(unpacked.chapters.length - 1, (initialPageRef.current ?? 1) - 1));
        if (savedCfi) {
          const idx = unpacked.chapters.findIndex((c) => c.cfi === savedCfi);
          if (idx >= 0) startIdx = idx;
        } else if (!initialPageRef.current) {
          // If the opening spine document is completely empty (no text and no rendered image),
          // advance to the first readable chapter so the reader never opens on a blank page.
          const firstReadable = unpacked.chapters.findIndex(
            (c) => c.page || c.plainText.length > 0 || /<(?:img|image)\b[^>]+data:/i.test(c.html),
          );
          if (firstReadable >= 0) startIdx = firstReadable;
        }
        setChapterIdx(startIdx);
      } catch (err) {
        if (!cancelled) setError(err instanceof Error ? err.message : "Failed to load EPUB");
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [book.id, accessToken, workerId]);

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

  // Persist CFI & percentage progress whenever the chapter changes.
  useEffect(() => {
    if (!parsed || parsed.chapters.length === 0) return;
    const ch = parsed.chapters[chapterIdx];
    if (!ch) return;
    const pct = (chapterIdx + 1) / parsed.chapters.length;
    saveProgress(book.id, {
      position_ms: 0,
      percent_complete: pct,
      playback_rate: 1.0,
      completed: chapterIdx + 1 >= parsed.chapters.length,
      selected_audio_stream: null,
      selected_subtitle_stream: null,
      ebook_locator: { cfi: ch.cfi, page_number: chapterIdx + 1, total_pages: parsed.chapters.length, scroll_pct: pct },
    });
  }, [book.id, chapterIdx, parsed]);

  return { parsed, chapterIdx, setChapterIdx, delivery, error, chapter: parsed?.chapters[chapterIdx] ?? null };
}
