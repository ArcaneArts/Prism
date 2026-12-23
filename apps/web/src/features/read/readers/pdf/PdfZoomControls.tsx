import { useRef } from "react";
import { ChevronDown, Maximize, MoveHorizontal, Scaling, ZoomIn, ZoomOut } from "lucide-react";
import { Button, IconButton, Menu, MenuItem } from "@prism/ui";
import type { PdfZoom } from "./usePdfLayout";

export function PdfZoomControls({ zoom, scale, onChange }: {
  zoom: PdfZoom;
  scale: number | null;
  onChange: (zoom: PdfZoom) => void;
}) {
  const trigger = useRef<HTMLButtonElement | null>(null);
  const select = (mode: PdfZoom) => {
    onChange(mode);
    trigger.current?.focus();
  };
  const percent = scale === null ? "…" : `${Math.round(scale * 100)}%`;
  return (
    <>
      <IconButton icon={ZoomOut} label="Zoom out" disabled={!scale || scale <= 0.05}
        onClick={() => scale && onChange(Math.max(0.05, scale / 1.2))} />
      <Menu width={180} align="end" trigger={props => (
        <Button
          {...props}
          onClick={event => {
            trigger.current = event.currentTarget;
            props.onClick(event);
          }}
          size="icon" variant="ghost" className="gap-1 text-xs tabular-nums sm:w-16"
          aria-label="Page size" title={`Page size (${percent})`}
        >
          <Scaling className="size-4 sm:hidden" />
          <span className="hidden sm:inline">{percent}</span>
          <ChevronDown className="hidden size-3 sm:inline" />
        </Button>
      )}>
        <MenuItem icon={MoveHorizontal} autoFocus={zoom !== "page"} selected={zoom === "width"} onSelect={() => select("width")}>
          Fit width
        </MenuItem>
        <MenuItem icon={Maximize} autoFocus={zoom === "page"} selected={zoom === "page"} onSelect={() => select("page")}>
          Fit page
        </MenuItem>
        <MenuItem selected={zoom === 1} onSelect={() => select(1)}>100%</MenuItem>
      </Menu>
      <IconButton icon={ZoomIn} label="Zoom in" disabled={!scale || scale >= 3}
        onClick={() => scale && onChange(Math.min(3, scale * 1.2))} />
    </>
  );
}
