import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { Button, Dialog, IconButton, Input, Segmented } from "@prism/ui";
import type { pdfjsLib } from "./pdfjs";

type Outline = NonNullable<Awaited<ReturnType<pdfjsLib.PDFDocumentProxy["getOutline"]>>>;
type Destination = NonNullable<Outline[number]["dest"]>;
const BATCH = 6;

function OutlineRows({ items, go }: { items: Outline; go: (dest: Destination) => void }) {
  return (
    <ul className="space-y-1">
      {items.map(({ title, dest, items: children }, index) => {
        if (!dest && !children.length) return null;
        return (
          <li key={index}>
            {dest ? (
              <Button variant="ghost" className="h-auto w-full justify-start whitespace-normal break-words px-2 text-left"
                onClick={() => go(dest)}>{title}</Button>
            ) : <span className="block p-2 text-sm font-medium">{title}</span>}
            {children.length > 0 && <div className="pl-4"><OutlineRows items={children} go={go} /></div>}
          </li>
        );
      })}
    </ul>
  );
}

function Preview({ doc, number }: { doc: pdfjsLib.PDFDocumentProxy; number: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let task: pdfjsLib.RenderTask | undefined;
    let closed = false;
    void doc.getPage(number).then(async page => {
      const canvas = ref.current;
      if (!canvas || closed) return;
      const size = page.getViewport({ scale: 1 });
      const viewport = page.getViewport({ scale: Math.min(192 / size.width, 248 / size.height) });
      canvas.width = Math.max(1, Math.floor(viewport.width));
      canvas.height = Math.max(1, Math.floor(viewport.height));
      task = page.render({ canvas, viewport });
      await task.promise;
    }).catch(() => { if (!closed) setFailed(true); });
    return () => {
      closed = true;
      task?.cancel();
    };
  }, [doc, number]);

  return (
    <span className="grid h-32 grid-cols-1 place-items-center" aria-hidden>
      {failed ? <span className="text-xs">No preview</span> :
        <canvas ref={ref} className="max-h-32 max-w-full rounded-sm bg-white shadow" />}
    </span>
  );
}

export function PdfContents({ doc, page, onGo, onClose }: {
  doc: pdfjsLib.PDFDocumentProxy;
  page: number;
  onGo: (number: number, offset: number) => void;
  onClose: () => void;
}) {
  const [outline, setOutline] = useState<Outline>();
  const [tab, setTab] = useState<"outline" | "pages">("outline");
  const [first, setFirst] = useState(() => page - (page - 1) % BATCH);
  const [error, setError] = useState("");
  const request = useRef(0);
  const last = Math.min(first + BATCH - 1, doc.numPages);

  useEffect(() => {
    let closed = false;
    void doc.getOutline().then(entries => {
      if (closed) return;
      setOutline(entries ?? []);
      if (!entries?.length) setTab("pages");
    }).catch(() => {
      if (closed) return;
      setOutline([]);
      setTab("pages");
      setError("Couldn’t open the outline. Choose a page instead.");
    });
    return () => { closed = true; request.current++; };
  }, [doc]);

  async function go(dest: Destination) {
    const id = ++request.current;
    setError("");
    try {
      const target = typeof dest === "string" ? await doc.getDestination(dest) : dest;
      const ref = target?.[0];
      if (ref == null) throw new Error();
      const index = typeof ref === "number" ? ref : await doc.getPageIndex(ref);
      if (!Number.isInteger(index) || index < 0 || index >= doc.numPages) throw new Error();
      if (id !== request.current) return;
      const kind = target?.[1]?.name;
      const y = kind === "XYZ" ? target?.[3] : kind === "FitR" ? target?.[5]
        : kind === "FitH" || kind === "FitBH" ? target?.[2] : null;
      let offset = 0;
      if (typeof y === "number" && Number.isFinite(y)) {
        const page = await doc.getPage(index + 1);
        const viewport = page.getViewport({ scale: 1 });
        const x = kind === "XYZ" || kind === "FitR" ? target?.[2] : null;
        const [, top] = viewport.convertToViewportPoint(typeof x === "number" ? x : 0, y);
        if (top != null && Number.isFinite(top)) offset = Math.max(0, Math.min(1, top / viewport.height));
      }
      if (id === request.current) onGo(index + 1, offset);
    } catch {
      if (id === request.current) setError("Couldn’t find this section. Choose another section or page.");
    }
  }

  return (
    <Dialog open onClose={onClose} title="Go to" error={error} data-testid="pdf-contents">
      <form tabIndex={-1} data-autofocus className="flex items-center gap-3 text-sm outline-none" onSubmit={event => {
        event.preventDefault();
        const number = Number(new FormData(event.currentTarget).get("page"));
        if (Number.isInteger(number) && number >= 1 && number <= doc.numPages) onGo(number, 0);
      }}>
        <Input aria-label="Page number" name="page" type="number" min={1} max={doc.numPages} required
          defaultValue={page} className="w-24" />
        <span className="flex-1">of {doc.numPages}</span>
        <Button size="sm" type="submit">Go</Button>
      </form>
      {outline && outline.length > 0 && (
        <Segmented value={tab} options={[{ value: "outline", label: "Outline" }, { value: "pages", label: "Pages" }]}
          onChange={next => { request.current++; setError(""); setTab(next); }} />
      )}
      {tab === "outline" ? (
        outline ? <OutlineRows items={outline} go={go} /> : <p role="status">Loading outline…</p>
      ) : (
        <>
          <div className="flex items-center justify-between text-xs">
            <IconButton label="Previous pages" icon={ChevronLeft} disabled={first === 1} onClick={() => setFirst(first - BATCH)} />
            <span aria-live="polite">Pages {first}–{last}</span>
            <IconButton label="Next pages" icon={ChevronRight} disabled={last === doc.numPages} onClick={() => setFirst(first + BATCH)} />
          </div>
          <div className="grid grid-cols-3 gap-2">
            {Array.from({ length: last - first + 1 }, (_, i) => first + i).map(number => (
              <button key={number} aria-label={`Page ${number}`} aria-current={number === page ? "page" : undefined}
                className="min-w-0 space-y-2 rounded-md bg-muted p-2 text-xs hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring aria-[current=page]:ring-2 aria-[current=page]:ring-primary"
                onClick={() => onGo(number, 0)}>
                <Preview doc={doc} number={number} />
                <span>{number}</span>
              </button>
            ))}
          </div>
        </>
      )}
    </Dialog>
  );
}
