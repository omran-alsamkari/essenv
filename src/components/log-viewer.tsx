import { useEffect, useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { cn } from "@/lib/utils";

const ROW_HEIGHT = 18;

/** Virtualized log list: only the visible lines are in the DOM, so 2000 lines stay cheap. */
export function LogViewer({ lines, className }: { lines: string[]; /** Height, default h-72. */ className?: string }) {
  const parentRef = useRef<HTMLDivElement>(null);
  const stickToBottom = useRef(true);

  const virtualizer = useVirtualizer({
    count: lines.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
  });

  // Follow new output unless the user scrolled up.
  useEffect(() => {
    if (stickToBottom.current && lines.length) virtualizer.scrollToIndex(lines.length - 1, { align: "end" });
  }, [lines.length, virtualizer]);

  const onScroll = () => {
    const el = parentRef.current;
    if (el) stickToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < ROW_HEIGHT * 2;
  };

  return (
    <div
      ref={parentRef}
      onScroll={onScroll}
      className={cn("h-72 overflow-auto rounded-lg border bg-background px-3 py-2 font-mono text-xs text-syntax-plain", className)}
    >
      {lines.length === 0 ? (
        <span className="text-muted-foreground">(no output yet)</span>
      ) : (
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((row) => (
            <div
              key={row.key}
              className="absolute left-0 w-full truncate whitespace-pre"
              style={{ height: ROW_HEIGHT, transform: `translateY(${row.start}px)`, lineHeight: `${ROW_HEIGHT}px` }}
              title={lines[row.index]}
            >
              {lines[row.index]}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
