import { useEffect, useMemo, useState } from "react";
import {
  ChevronLeft,
  ChevronRight,
  List,
  Search,
  ShieldCheck,
  Type,
  X,
} from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import {
  cacheFileDecryptionKey,
  decryptAllWebCrypto,
  parseEpubArchive,
  type ParsedEpubBook,
} from "@prism/player";
import { Badge, Button, Input } from "@prism/ui";
import { prismClient, useAuthStore } from "../lib/store";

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

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col bg-zinc-950 text-zinc-100"
      data-testid="epub-reader-modal"
    >
      {/* Top Toolbar */}
      <div className="flex items-center justify-between px-4 h-12 border-b border-zinc-800 bg-zinc-950/95 shrink-0 gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <Button
            size="icon"
            variant={showToc ? "secondary" : "ghost"}
            onClick={() => setShowToc(!showToc)}
            title="Table of Contents"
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
            title="Typography & Theme"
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
              Table of Contents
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
                    ? "bg-violet-950/60 text-violet-200 font-medium"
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
              placeholder="Search inside book..."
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
                  <div className="font-semibold text-violet-300">{h.title}</div>
                  <div className="text-muted-foreground line-clamp-2">...{h.snippet}...</div>
                </button>
              ))}
            </div>
          </aside>
        )}

        <div
          className={`flex-1 overflow-y-auto p-6 md:p-10 ${THEME_CLASSES[theme]} ${FONT_CLASSES[fontFamily]}`}
          data-testid="epub-content-viewport"
        >
          {error ? (
            <div className="max-w-lg mx-auto rounded border border-red-800 bg-red-950/60 p-4 text-sm text-red-200">
              {error}
            </div>
          ) : !parsed ? (
            <div className="text-center text-sm opacity-60 pt-16">
              Loading & decrypting EPUB...
            </div>
          ) : layout === "scroll" ? (
            <div
              className="mx-auto max-w-2xl space-y-10 leading-relaxed"
              style={{ fontSize: `${fontSizePx}px` }}
            >
              {parsed.chapters.map((ch) => (
                <article
                  key={ch.index}
                  className="prose prose-invert max-w-none"
                  dangerouslySetInnerHTML={{ __html: ch.html }}
                />
              ))}
            </div>
          ) : currentChapter ? (
            <article
              className="mx-auto max-w-2xl leading-relaxed space-y-4"
              style={{ fontSize: `${fontSizePx}px` }}
              dangerouslySetInnerHTML={{ __html: currentChapter.html }}
            />
          ) : null}
        </div>
      </div>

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
