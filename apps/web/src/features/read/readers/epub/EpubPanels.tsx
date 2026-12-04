import { useMemo, useState } from "react";
import type { ParsedEpubBook } from "@prism/player";
import { Button, Input, List, ListRow, Segmented } from "@prism/ui";

/** Beside the page on wide screens, over it on phones. */
const PANEL = "absolute inset-y-0 left-0 z-10 w-72 max-w-[85vw] shrink-0 overflow-y-auto bg-card p-3 shadow-2xl sm:static sm:shadow-none";

/** Table of contents as list tiles; the current chapter is highlighted. */
export function TocPanel({ book, current, onGo }: { book: ParsedEpubBook; current: number; onGo: (chapterIndex: number) => void }) {
  return (
    <aside className={PANEL} aria-label="Contents" data-testid="epub-toc">
      <List title="Contents">
        {book.toc.map((entry, idx) => (
          <ListRow
            key={`${entry.href}-${idx}`}
            className="min-h-10"
            title={<span className="truncate font-normal">{entry.title}</span>}
            active={entry.chapterIndex === current}
            aria-current={entry.chapterIndex === current ? "true" : undefined}
            onClick={() => onGo(entry.chapterIndex)}
          />
        ))}
      </List>
    </aside>
  );
}

/** Full-text search across chapters; each hit is a tile with the chapter and a snippet. */
export function SearchPanel({ book, onGo }: { book: ParsedEpubBook; onGo: (chapterIndex: number) => void }) {
  const [query, setQuery] = useState("");
  const hits = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [];
    return book.chapters
      .filter((ch) => ch.plainText.toLowerCase().includes(q))
      .map((ch) => {
        const pos = ch.plainText.toLowerCase().indexOf(q);
        return { chapterIndex: ch.index, title: ch.title, snippet: ch.plainText.slice(Math.max(0, pos - 40), pos + 100) };
      });
  }, [book, query]);
  return (
    <aside className={`${PANEL} space-y-2`} aria-label="Search" data-testid="epub-search">
      <Input autoFocus placeholder="Search this book" value={query} onChange={(e) => setQuery(e.target.value)} data-testid="epub-search-input" />
      <List>
        {hits.map((h) => (
          <ListRow
            key={h.chapterIndex}
            title={<span className="truncate text-tint-300">{h.title}</span>}
            detail={<span className="line-clamp-2 whitespace-normal">…{h.snippet}…</span>}
            onClick={() => onGo(h.chapterIndex)}
          />
        ))}
      </List>
      {query.trim() && hits.length === 0 && <p className="px-1 text-xs text-muted-foreground">No matches</p>}
    </aside>
  );
}

export type ReaderTheme = "light" | "sepia" | "dark" | "oled";
export type FontFamily = "serif" | "sans" | "mono";
export type LayoutMode = "paginated" | "scroll";

export interface Appearance {
  theme: ReaderTheme;
  font: FontFamily;
  size: number;
  layout: LayoutMode;
}

export const THEME_CLASSES: Record<ReaderTheme, string> = {
  light: "bg-white text-zinc-900",
  sepia: "bg-[#f4ecd8] text-[#3b2f1e]",
  dark: "bg-zinc-900 text-zinc-100",
  oled: "bg-black text-zinc-200",
};

const THEME_LABEL: Record<ReaderTheme, string> = { light: "Light", sepia: "Sepia", dark: "Dark", oled: "Black" };
const FONT_LABEL: Record<FontFamily, string> = { serif: "Serif", sans: "Sans", mono: "Mono" };

export const FONT_CLASSES: Record<FontFamily, string> = { serif: "font-serif", sans: "font-sans", mono: "font-mono" };

/** Page theme, font, size and layout, in a strip under the reader bar. */
export function AppearanceBar({ value, onChange }: { value: Appearance; onChange: (next: Appearance) => void }) {
  const set = <K extends keyof Appearance>(key: K, v: Appearance[K]) => onChange({ ...value, [key]: v });
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-2 bg-card px-4 py-2 text-xs" data-testid="epub-appearance">
      <Segmented
        value={value.theme}
        onChange={(t) => set("theme", t)}
        options={(Object.keys(THEME_LABEL) as ReaderTheme[]).map((t) => ({ value: t, label: THEME_LABEL[t] }))}
      />
      <Segmented
        value={value.font}
        onChange={(f) => set("font", f)}
        options={(Object.keys(FONT_LABEL) as FontFamily[]).map((f) => ({ value: f, label: FONT_LABEL[f] }))}
      />
      <div className="flex items-center gap-1">
        <Button size="sm" variant="outline" aria-label="Smaller text" onClick={() => set("size", Math.max(13, value.size - 2))}>
          A−
        </Button>
        <span className="w-10 text-center tabular-nums">{value.size}px</span>
        <Button size="sm" variant="outline" aria-label="Larger text" onClick={() => set("size", Math.min(28, value.size + 2))}>
          A+
        </Button>
      </div>
      <Segmented
        value={value.layout}
        onChange={(l) => set("layout", l)}
        options={[
          { value: "paginated", label: "Paginated" },
          { value: "scroll", label: "Scroll" },
        ]}
      />
    </div>
  );
}
