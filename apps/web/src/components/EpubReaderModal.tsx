import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  Bookmark,
  ChevronLeft,
  NotebookPen,
  ChevronRight,
  List,
  Search,
  ShieldCheck,
  Type,
  X,
} from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import {
  cacheFileDecryptionKey,
  cfiRangeFromSelection,
  cfiSpineStep,
  decryptAllWebCrypto,
  parseEpubArchive,
  resolveCfiRange,
  type CfiNode,
  type EpubChapter,
  type ParsedEpubBook,
} from "@prism/player";
import { Badge, Button, Input } from "@prism/ui";
import { prismClient, useAuthStore } from "../lib/store";
import { HIGHLIGHT_CSS, useAnnotations, type HighlightColor } from "../lib/useAnnotations";
import { useReadingSession } from "../lib/useReadingSession";
import { AnnotationsPanel } from "./AnnotationsPanel";
import { SelectionToolbar } from "./SelectionToolbar";

type ReaderTheme = "light" | "sepia" | "dark" | "oled";
type FontFamily = "serif" | "sans" | "mono";
type LayoutMode = "paginated" | "scroll";

interface EpubReaderModalProps {
  book: MediaItemSummaryDto;
  onClose: () => void;
}

const THEME_CLASSES: Record<ReaderTheme, string> = {
  light: "bg-white text-zinc-900",
  sepia: "bg-[#f4ecd8] text-[#3b2f1e]",
  dark: "bg-zinc-900 text-zinc-100",
  oled: "bg-black text-zinc-200",
};

const FONT_CLASSES: Record<FontFamily, string> = {
  serif: "font-serif",
  sans: "font-sans",
  mono: "font-mono",
};

export function EpubReaderModal({ book, onClose }: EpubReaderModalProps) {
  const { accessToken, workerId } = useAuthStore();
  const [parsed, setParsed] = useState<ParsedEpubBook | null>(null);
  const [chapterIdx, setChapterIdx] = useState<number>(
    Math.max(0, (book.progress?.ebook_locator?.page_number ?? 1) - 1)
  );
  const [theme, setTheme] = useState<ReaderTheme>("dark");
  const [fontFamily, setFontFamily] = useState<FontFamily>("serif");
  const [fontSizePx, setFontSizePx] = useState<number>(18);
  const [layout, setLayout] = useState<LayoutMode>("paginated");
  const [showToc, setShowToc] = useState(false);
  const [showSearch, setShowSearch] = useState(false);
  const [showTypography, setShowTypography] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [deliveryLabel, setDeliveryLabel] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [selection, setSelection] = useState<{
    cfi: string;
    text: string;
    chapterTitle: string;
    x: number;
    y: number;
  } | null>(null);
  const annotations = useAnnotations(book.id);
  const session = useReadingSession(book.id);
  const prevChapterRef = useRef<number | null>(null);
  const viewportRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let cancelled = false;

    async function load() {
      try {
        const sess = await prismClient.createPlaybackSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: {
            video_codecs: [],
            audio_codecs: [],
            containers: ["epub"],
            supports_s3_direct_decrypt: true,
            max_bitrate_bps: null,
          },
        });
        if (cancelled) return;

        let epubBytes: Uint8Array;
        if (sess.delivery === "s3_direct") {
          setDeliveryLabel(sess.decryption ? "Direct Encrypted S3" : "Direct S3");
          if (sess.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
            const platform = window.__PRISM_PLATFORM__;
            if (platform?.resolveEncryptedStreamUrl) {
              const localUrl = await platform.resolveEncryptedStreamUrl(
                sess.stream_url,
                sess.decryption,
                "application/epub+zip"
              );
              const r = await fetch(localUrl);
              epubBytes = new Uint8Array(await r.arrayBuffer());
            } else {
              const r = await fetch(sess.stream_url);
              if (!r.ok) throw new Error(`Direct S3 EPUB fetch failed (${r.status})`);
              const ct = new Uint8Array(await r.arrayBuffer());
              epubBytes = await decryptAllWebCrypto(sess.decryption, ct);
            }
          } else {
            const r = await fetch(sess.stream_url);
            epubBytes = new Uint8Array(await r.arrayBuffer());
          }
        } else {
          setDeliveryLabel("Worker Stream");
          const url = `${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          const r = await fetch(url);
          if (!r.ok) throw new Error(`EPUB fetch failed (${r.status})`);
          epubBytes = new Uint8Array(await r.arrayBuffer());
        }

        if (cancelled) return;
        const unpacked = parseEpubArchive(epubBytes);
        setParsed(unpacked);

        // Restore chapter from saved CFI if present
        const savedCfi = book.progress?.ebook_locator?.cfi;
        if (savedCfi) {
          const idx = unpacked.chapters.findIndex((c) => c.cfi === savedCfi);
          if (idx >= 0) setChapterIdx(idx);
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : "Failed to load EPUB");
        }
      }
    }

    void load();
    return () => {
      cancelled = true;
    };
  }, [book.id, book.progress?.ebook_locator?.cfi, accessToken, workerId]);

  // Reading-session accounting: finishing a chapter counts its estimated pages (~1800 chars/page).
  useEffect(() => {
    if (!parsed || parsed.chapters.length === 0) return;
    const prev = prevChapterRef.current;
    prevChapterRef.current = chapterIdx;
    if (prev !== null && chapterIdx > prev) {
      let pages = 0;
      for (let i = prev; i < chapterIdx; i++) {
        pages += Math.max(1, Math.round((parsed.chapters[i]?.plainText.length ?? 0) / 1800));
      }
      session.addPages(pages);
    }
    if (prev !== null && chapterIdx + 1 >= parsed.chapters.length) {
      session.addPages(Math.max(1, Math.round((parsed.chapters[chapterIdx]?.plainText.length ?? 0) / 1800)));
      session.markCompleted();
    }
  }, [chapterIdx, parsed, session]);

  // Persist CFI & percentage progress whenever chapter changes
  useEffect(() => {
    if (!parsed || parsed.chapters.length === 0) return;
    const ch = parsed.chapters[chapterIdx];
    if (!ch) return;
    const pct = (chapterIdx + 1) / parsed.chapters.length;
    void prismClient.updateProgress(book.id, {
      position_ms: 0,
      percent_complete: pct,
      playback_rate: 1.0,
      completed: chapterIdx + 1 >= parsed.chapters.length,
      selected_audio_stream: null,
      selected_subtitle_stream: null,
      ebook_locator: {
        cfi: ch.cfi,
        page_number: chapterIdx + 1,
        total_pages: parsed.chapters.length,
        scroll_pct: pct,
      },
    });
  }, [book.id, chapterIdx, parsed]);

  const searchHits = useMemo(() => {
    if (!parsed || !searchQuery.trim()) return [];
    const q = searchQuery.trim().toLowerCase();
    return parsed.chapters
      .filter((ch) => ch.plainText.toLowerCase().includes(q))
      .map((ch) => {
        const pos = ch.plainText.toLowerCase().indexOf(q);
        const snippet = ch.plainText.slice(Math.max(0, pos - 40), pos + 100);
        return { chapterIndex: ch.index, title: ch.title, snippet };
      });
  }, [parsed, searchQuery]);

  const currentChapter = parsed?.chapters[chapterIdx] ?? null;
  const currentSpine = currentChapter ? cfiSpineStep(currentChapter.cfi) : null;
  const chapterBookmark = annotations.annotations.find(
    (a) => a.kind === "bookmark" && a.locator.type === "epub_cfi" && cfiSpineStep(a.locator.cfi_range) === currentSpine
  );

  const captureSelection = useCallback(() => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      setSelection(null);
      return;
    }
    const range = sel.getRangeAt(0);
    const articleOf = (n: Node) =>
      (n.nodeType === Node.ELEMENT_NODE ? (n as Element) : n.parentElement)?.closest<HTMLElement>("article[data-spine-step]") ?? null;
    const article = articleOf(range.startContainer);
    const text = range.toString().trim();
    if (!article || article !== articleOf(range.endContainer) || !text) {
      setSelection(null);
      return;
    }
    try {
      const cfi = cfiRangeFromSelection(article as unknown as CfiNode, Number(article.dataset.spineStep), {
        startContainer: range.startContainer as unknown as CfiNode,
        startOffset: range.startOffset,
        endContainer: range.endContainer as unknown as CfiNode,
        endOffset: range.endOffset,
      });
      const rect = range.getBoundingClientRect();
      setSelection({ cfi, text, chapterTitle: article.dataset.chapterTitle ?? "", x: rect.left + rect.width / 2, y: rect.top });
    } catch {
      setSelection(null);
    }
  }, []);

  const saveHighlight = async (color: HighlightColor, withNote: boolean) => {
    if (!selection) return;
    const created = await annotations.create({
      kind: "highlight",
      locator: { type: "epub_cfi", cfi_range: selection.cfi },
      chapter_title: selection.chapterTitle || null,
      selected_text: selection.text,
      note_markdown: null,
      color,
    });
    window.getSelection()?.removeAllRanges();
    setSelection(null);
    if (withNote) {
      setShowAnnotations(true);
      setEditId(created.id);
    }
  };

  const toggleChapterBookmark = async () => {
    if (!currentChapter) return;
    if (chapterBookmark) {
      await annotations.remove(chapterBookmark.id);
      return;
    }
    await annotations.create({
      kind: "bookmark",
      locator: { type: "epub_cfi", cfi_range: currentChapter.cfi },
      chapter_title: currentChapter.title,
      selected_text: null,
      note_markdown: null,
      color: null,
    });
  };

  const jumpTo = (a: AnnotationDto) => {
    if (!parsed || a.locator.type !== "epub_cfi") return;
    const spine = cfiSpineStep(a.locator.cfi_range);
    const idx = parsed.chapters.findIndex((c) => cfiSpineStep(c.cfi) === spine);
    if (idx >= 0) setChapterIdx(idx);
    window.setTimeout(() => {
      document
        .querySelector(`[data-testid="epub-highlight-${a.id}"] > div`)
        ?.scrollIntoView({ block: "center", behavior: "smooth" });
    }, 80);
  };

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col bg-zinc-950 text-zinc-100 pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]"
      data-testid="epub-reader-modal"
    >
      {/* Top Toolbar */}
      <div className="flex items-center justify-between px-4 h-12 border-b border-zinc-800 bg-zinc-950/95 shrink-0 gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <Button
            size="icon"
            variant={showToc ? "secondary" : "ghost"}
            onClick={() => setShowToc(!showToc)}
            title="Contents"
            data-testid="epub-toc-btn"
          >
            <List className="h-4 w-4" />
          </Button>
          <span className="text-sm font-semibold truncate">{book.title}</span>
          {deliveryLabel && (
            <Badge
              variant={deliveryLabel.includes("Encrypted") ? "success" : "secondary"}
              data-testid="epub-delivery-badge"
            >
              <ShieldCheck className="h-3 w-3 mr-1" />
              {deliveryLabel}
            </Badge>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <Button
            size="icon"
            variant={chapterBookmark ? "secondary" : "ghost"}
            onClick={() => void toggleChapterBookmark()}
            title={chapterBookmark ? "Remove chapter bookmark" : "Bookmark this chapter"}
            data-testid="epub-bookmark-btn"
            data-bookmarked={chapterBookmark ? "true" : "false"}
          >
            <Bookmark className={`h-4 w-4 ${chapterBookmark ? "fill-current" : ""}`} />
          </Button>
          <Button
            size="icon"
            variant={showAnnotations ? "secondary" : "ghost"}
            onClick={() => setShowAnnotations(!showAnnotations)}
            title="Notes & highlights"
            data-testid="epub-annotations-btn"
          >
            <NotebookPen className="h-4 w-4" />
            {annotations.annotations.length > 0 && (
              <span className="ml-0.5 text-[10px] tabular-nums" data-testid="epub-annotation-count">
                {annotations.annotations.length}
              </span>
            )}
          </Button>
          <Button
            size="icon"
            variant={showSearch ? "secondary" : "ghost"}
            onClick={() => setShowSearch(!showSearch)}
            title="Search in book"
            data-testid="epub-search-btn"
          >
            <Search className="h-4 w-4" />
          </Button>
          <Button
            size="icon"
            variant={showTypography ? "secondary" : "ghost"}
            onClick={() => setShowTypography(!showTypography)}
            title="Appearance"
            data-testid="epub-typography-btn"
          >
            <Type className="h-4 w-4" />
          </Button>
          <Button size="icon" variant="ghost" onClick={onClose} data-testid="close-epub-btn">
            <X className="h-5 w-5" />
          </Button>
        </div>
      </div>

      {/* Typography / Theme Popover Bar */}
      {showTypography && (
        <div className="flex flex-wrap items-center gap-3 px-4 py-2 border-b border-zinc-800 bg-zinc-900 text-xs">
          <div className="flex items-center gap-1">
            <span className="text-muted-foreground mr-1">Theme:</span>
            {(["light", "sepia", "dark", "oled"] as ReaderTheme[]).map((t) => (
              <Button
                key={t}
                size="sm"
                variant={theme === t ? "default" : "outline"}
                onClick={() => setTheme(t)}
              >
                {t}
              </Button>
            ))}
          </div>
          <div className="flex items-center gap-1">
            <span className="text-muted-foreground mr-1">Font:</span>
            {(["serif", "sans", "mono"] as FontFamily[]).map((f) => (
              <Button
                key={f}
                size="sm"
                variant={fontFamily === f ? "default" : "outline"}
                onClick={() => setFontFamily(f)}
              >
                {f}
              </Button>
            ))}
          </div>
          <div className="flex items-center gap-1">
            <Button size="sm" variant="outline" onClick={() => setFontSizePx((s) => Math.max(13, s - 2))}>
              A-
            </Button>
            <span className="px-1">{fontSizePx}px</span>
            <Button size="sm" variant="outline" onClick={() => setFontSizePx((s) => Math.min(28, s + 2))}>
              A+
            </Button>
          </div>
          <div className="flex items-center gap-1">
            <Button
              size="sm"
              variant={layout === "paginated" ? "default" : "outline"}
              onClick={() => setLayout("paginated")}
            >
              Paginated
            </Button>
            <Button
              size="sm"
              variant={layout === "scroll" ? "default" : "outline"}
              onClick={() => setLayout("scroll")}
            >
              Scroll
            </Button>
          </div>
        </div>
      )}

      {/* Main Content Area + Optional TOC / Search Drawers */}
      <div className="flex-1 flex min-h-0 overflow-hidden">
        {showToc && parsed && (
          <aside className="w-64 border-r border-zinc-800 bg-zinc-950 overflow-y-auto p-3 space-y-1 shrink-0">
            <h3 className="text-xs font-semibold uppercase text-muted-foreground px-2 pb-1">
              Contents
            </h3>
            {parsed.toc.map((entry, idx) => (
              <button
                key={`${entry.href}-${idx}`}
                type="button"
                onClick={() => {
                  setChapterIdx(entry.chapterIndex);
                  setShowToc(false);
                }}
                className={`w-full text-left px-2 py-1.5 rounded text-sm truncate ${
                  entry.chapterIndex === chapterIdx
                    ? "bg-tint-950/60 text-tint-200 font-medium"
                    : "hover:bg-zinc-900"
                }`}
              >
                {entry.title}
              </button>
            ))}
          </aside>
        )}

        {showSearch && parsed && (
          <aside className="w-72 border-r border-zinc-800 bg-zinc-950 overflow-y-auto p-3 space-y-2 shrink-0">
            <Input
              placeholder="Search this book"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              data-testid="epub-search-input"
            />
            <div className="space-y-1.5">
              {searchHits.map((h) => (
                <button
                  key={h.chapterIndex}
                  type="button"
                  onClick={() => {
                    setChapterIdx(h.chapterIndex);
                    setShowSearch(false);
                  }}
                  className="w-full text-left p-2 rounded border border-zinc-800 hover:bg-zinc-900 text-xs space-y-0.5"
                >
                  <div className="font-semibold text-tint-300">{h.title}</div>
                  <div className="text-muted-foreground line-clamp-2">...{h.snippet}...</div>
                </button>
              ))}
            </div>
          </aside>
        )}

        <div
          ref={viewportRef}
          className={`flex-1 overflow-y-auto p-6 md:p-10 ${THEME_CLASSES[theme]} ${FONT_CLASSES[fontFamily]}`}
          data-testid="epub-content-viewport"
          onMouseUp={captureSelection}
          onKeyUp={captureSelection}
          onTouchEnd={captureSelection}
          onScroll={() => selection && setSelection(null)}
        >
          {error ? (
            <div className="max-w-lg mx-auto rounded border border-red-800 bg-red-950/60 p-4 text-sm text-red-200">
              {error}
            </div>
          ) : !parsed ? (
            <div className="text-center text-sm opacity-60 pt-16">
              Loading…
            </div>
          ) : layout === "scroll" ? (
            <div
              className="mx-auto max-w-2xl space-y-10 leading-relaxed"
              style={{ fontSize: `${fontSizePx}px` }}
            >
              {parsed.chapters.map((ch) => (
                <ChapterArticle
                  key={ch.index}
                  chapter={ch}
                  annotations={annotations.annotations}
                  layoutKey={`${fontSizePx}-${fontFamily}-${layout}`}
                  className="prose prose-invert max-w-none"
                />
              ))}
            </div>
          ) : currentChapter ? (
            <div className="mx-auto max-w-2xl" style={{ fontSize: `${fontSizePx}px` }}>
              <ChapterArticle
                key={currentChapter.index}
                chapter={currentChapter}
                annotations={annotations.annotations}
                layoutKey={`${fontSizePx}-${fontFamily}-${layout}`}
                className="leading-relaxed space-y-4"
              />
            </div>
          ) : null}
        </div>

        {showAnnotations && (
          <AnnotationsPanel
            title={book.title}
            author={book.author_or_artist}
            api={annotations}
            onJump={jumpTo}
            onClose={() => setShowAnnotations(false)}
            editId={editId}
            onEditDone={() => setEditId(null)}
          />
        )}
      </div>

      {selection && (
        <SelectionToolbar
          x={selection.x}
          y={selection.y}
          testIdPrefix="epub"
          onHighlight={(c) => void saveHighlight(c, false)}
          onNote={() => void saveHighlight("yellow", true)}
        />
      )}

      {/* Bottom Pagination Footer */}
      {parsed && (
        <div className="flex items-center justify-between px-4 h-12 border-t border-zinc-800 bg-zinc-950 shrink-0 text-xs">
          <Button
            size="sm"
            variant="outline"
            disabled={chapterIdx <= 0}
            onClick={() => setChapterIdx((i) => Math.max(0, i - 1))}
            data-testid="epub-prev-btn"
          >
            <ChevronLeft className="h-4 w-4" /> Prev Chapter
          </Button>
          <span className="text-muted-foreground" data-testid="epub-chapter-indicator">
            Chapter {chapterIdx + 1} of {parsed.chapters.length}
            {currentChapter ? ` — ${currentChapter.title}` : ""}
          </span>
          <Button
            size="sm"
            variant="outline"
            disabled={chapterIdx + 1 >= parsed.chapters.length}
            onClick={() => setChapterIdx((i) => Math.min(parsed.chapters.length - 1, i + 1))}
            data-testid="epub-next-btn"
          >
            Next Chapter <ChevronRight className="h-4 w-4" />
          </Button>
        </div>
      )}
    </div>
  );
}

interface HighlightBox {
  id: string;
  color: string;
  hasNote: boolean;
  rects: { l: number; t: number; w: number; h: number }[];
}

/**
 * One rendered spine item (`<body>` contents) plus a non-mutating highlight overlay: CFI ranges
 * are resolved against the live DOM and painted as rectangles behind the text, so the chapter's
 * DOM (and therefore every other CFI) is never altered.
 */
function ChapterArticle({
  chapter,
  annotations,
  layoutKey,
  className,
}: {
  chapter: EpubChapter;
  annotations: AnnotationDto[];
  layoutKey: string;
  className: string;
}) {
  const ref = useRef<HTMLElement | null>(null);
  const spineStep = cfiSpineStep(chapter.cfi);
  const [boxes, setBoxes] = useState<HighlightBox[]>([]);
  const html = useMemo(() => ({ __html: chapter.html }), [chapter.html]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const compute = () => {
      const base = el.getBoundingClientRect();
      const out: HighlightBox[] = [];
      for (const a of annotations) {
        if (a.locator.type !== "epub_cfi" || a.kind === "bookmark") continue;
        if (cfiSpineStep(a.locator.cfi_range) !== spineStep) continue;
        const r = resolveCfiRange(el as unknown as CfiNode, a.locator.cfi_range);
        if (!r) continue;
        const range = document.createRange();
        try {
          range.setStart(r.startNode as unknown as Node, r.startOffset);
          range.setEnd(r.endNode as unknown as Node, r.endOffset);
        } catch {
          continue;
        }
        const rects = Array.from(range.getClientRects())
          .filter((x) => x.width > 0.5 && x.height > 0.5)
          .map((x) => ({ l: x.left - base.left, t: x.top - base.top, w: x.width, h: x.height }));
        out.push({ id: a.id, color: a.color ?? "yellow", hasNote: Boolean(a.note_markdown), rects });
      }
      setBoxes(out);
    };
    compute();
    const ro = new ResizeObserver(compute);
    ro.observe(el);
    return () => ro.disconnect();
  }, [annotations, spineStep, html, layoutKey]);

  return (
    <div className="relative">
      <div className="pointer-events-none absolute inset-0" aria-hidden>
        {boxes.map((b) => (
          <div
            key={b.id}
            data-testid={`epub-highlight-${b.id}`}
            data-color={b.color}
            data-has-note={b.hasNote ? "true" : "false"}
            data-rects={b.rects.length}
          >
            {b.rects.map((r, i) => (
              <div
                key={i}
                className="absolute rounded-[3px]"
                style={{
                  left: r.l,
                  top: r.t,
                  width: r.w,
                  height: r.h,
                  background: HIGHLIGHT_CSS[b.color] ?? HIGHLIGHT_CSS.yellow,
                  borderBottom: b.hasNote ? "2px dotted rgba(167, 139, 250, 0.9)" : undefined,
                }}
              />
            ))}
          </div>
        ))}
      </div>
      <article
        ref={ref}
        className={`relative ${className}`}
        data-spine-step={spineStep ?? undefined}
        data-chapter-title={chapter.title}
        dangerouslySetInnerHTML={html}
      />
    </div>
  );
}
