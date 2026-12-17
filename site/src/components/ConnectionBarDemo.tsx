import { useCallback, useEffect, useRef, useState } from "react"
import { ArrowDown, ArrowUp, Pin } from "lucide-react"
import { Button } from "@/components/ui/button"
import { RdpLogo } from "@/components/RdpLogo"
import { cn } from "@/lib/utils"

type Edge = "top" | "bottom" | "left" | "right"

const MARGIN = 10
const SNAP = 24
const DRAG_START = 4

const PROBES = [
  { src: "RDP", ms: "11" },
  { src: "GW", ms: "4" },
  { src: "TCP", ms: "6" },
]

const SHORTCUTS = [
  { action: "Toggle full screen", shortcut: "Ctrl + Alt + Break" },
  { action: "Send Ctrl + Alt + Del", shortcut: "Ctrl + Alt + End" },
  { action: "Move connection bar", shortcut: "Drag logo to edge" },
  { action: "Toggle inline rates", shortcut: "Click signal bars" },
]

function edgeDistance(edge: Edge, x: number, y: number, w: number, h: number) {
  if (edge === "top") return y
  if (edge === "bottom") return h - 1 - y
  if (edge === "left") return x
  return w - 1 - x
}

export function ConnectionBarDemo() {
  const stageRef = useRef<HTMLDivElement>(null)
  const barRef = useRef<HTMLDivElement>(null)
  const dragRef = useRef<{
    pointerId: number
    fromLogo: boolean
    startX: number
    startY: number
    grip: number
    moved: boolean
  } | null>(null)
  const suppressLogoClick = useRef(false)

  const [edge, setEdge] = useState<Edge>("top")
  const [along, setAlong] = useState(0.5)
  const [collapsed, setCollapsed] = useState(false)
  const [showRates, setShowRates] = useState(true)
  const [pinned, setPinned] = useState(true)
  const [probeIdx, setProbeIdx] = useState(0)
  const [isDragging, setIsDragging] = useState(false)
  const [hasDragged, setHasDragged] = useState(false)
  const [coords, setCoords] = useState({ left: MARGIN, top: MARGIN })

  const edgeRef = useRef<Edge>(edge)
  edgeRef.current = edge

  const recomputePosition = useCallback((nextEdge: Edge, nextAlong: number) => {
    const stage = stageRef.current
    const bar = barRef.current
    if (!stage || !bar) return
    const sw = stage.clientWidth
    const sh = stage.clientHeight
    const bw = bar.offsetWidth
    const bh = bar.offsetHeight
    const slide = (len: number, space: number) => {
      const room = Math.max(0, space - len - 2 * MARGIN)
      return MARGIN + Math.round(room * nextAlong)
    }

    let left = MARGIN
    let top = MARGIN
    if (nextEdge === "top") {
      left = slide(bw, sw)
      top = MARGIN
    } else if (nextEdge === "bottom") {
      left = slide(bw, sw)
      top = Math.max(MARGIN, sh - bh - MARGIN)
    } else if (nextEdge === "left") {
      left = MARGIN
      top = slide(bh, sh)
    } else {
      left = Math.max(MARGIN, sw - bw - MARGIN)
      top = slide(bh, sh)
    }
    setCoords({ left, top })
  }, [])

  useEffect(() => {
    const id = requestAnimationFrame(() => recomputePosition(edge, along))
    return () => cancelAnimationFrame(id)
  }, [edge, along, collapsed, showRates, probeIdx, recomputePosition])

  useEffect(() => {
    const onResize = () => recomputePosition(edgeRef.current, along)
    window.addEventListener("resize", onResize)
    return () => window.removeEventListener("resize", onResize)
  }, [along, recomputePosition])

  const onHandlePointerDown = (
    e: React.PointerEvent<HTMLElement>,
    fromLogo: boolean
  ) => {
    if (e.button !== 0 && e.pointerType === "mouse") return
    const stage = stageRef.current
    const bar = barRef.current
    if (!stage || !bar) return
    const stageRect = stage.getBoundingClientRect()
    const barRect = bar.getBoundingClientRect()
    const vertical = edgeRef.current === "left" || edgeRef.current === "right"

    dragRef.current = {
      pointerId: e.pointerId,
      fromLogo,
      startX: e.clientX - stageRect.left,
      startY: e.clientY - stageRect.top,
      grip: vertical ? e.clientY - barRect.top : e.clientX - barRect.left,
      moved: false,
    }
    e.currentTarget.setPointerCapture(e.pointerId)
  }

  const onHandlePointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const drag = dragRef.current
    const stage = stageRef.current
    const bar = barRef.current
    if (!drag || drag.pointerId !== e.pointerId || !stage || !bar) return

    const stageRect = stage.getBoundingClientRect()
    const px = e.clientX - stageRect.left
    const py = e.clientY - stageRect.top
    const delta = Math.max(Math.abs(px - drag.startX), Math.abs(py - drag.startY))
    if (!drag.moved && delta < DRAG_START) return

    drag.moved = true
    setIsDragging(true)
    setHasDragged(true)

    const sw = stageRect.width
    const sh = stageRect.height
    const edges: Edge[] = ["top", "bottom", "left", "right"]
    let nearest: Edge = edgeRef.current
    let nearestDist = Infinity
    for (const candidate of edges) {
      const dist = edgeDistance(candidate, px, py, sw, sh)
      if (dist < nearestDist) {
        nearestDist = dist
        nearest = candidate
      }
    }

    let activeEdge = edgeRef.current
    if (nearestDist + SNAP < edgeDistance(activeEdge, px, py, sw, sh)) {
      activeEdge = nearest
      edgeRef.current = nearest
      setEdge(nearest)
    }

    const vertical = activeEdge === "left" || activeEdge === "right"
    const len = vertical ? bar.offsetHeight : bar.offsetWidth
    const space = vertical ? sh : sw
    const coord = vertical ? py : px
    const room = space - len - 2 * MARGIN
    let nextAlong = along
    if (room > 0) {
      const start = Math.max(0, Math.min(room, coord - Math.min(drag.grip, len) - MARGIN))
      if (start <= SNAP) nextAlong = 0
      else if (room - start <= SNAP) nextAlong = 1
      else if (Math.abs(start - room / 2) <= SNAP) nextAlong = 0.5
      else nextAlong = start / room
    }
    setAlong(nextAlong)
    recomputePosition(activeEdge, nextAlong)
  }

  const onHandlePointerEnd = (e: React.PointerEvent<HTMLElement>) => {
    const drag = dragRef.current
    if (!drag || drag.pointerId !== e.pointerId) return
    if (drag.moved && drag.fromLogo) {
      suppressLogoClick.current = true
    }
    dragRef.current = null
    setIsDragging(false)
  }

  const vertical = edge === "left" || edge === "right"
  const probe = PROBES[probeIdx]

  return (
    <section id="toolbar" className="border-b border-border py-16 sm:py-20">
      <div className="mx-auto max-w-5xl px-5 sm:px-8">
        <h2 className="mb-2 text-balance text-2xl font-bold tracking-[-0.025em] text-white sm:text-3xl">
          A full-screen toolbar that stays out of your way
        </h2>
        <p className="mb-8 max-w-xl text-sm text-muted-foreground sm:text-base">
          Dock it to any screen edge, shrink it to a small icon, or click the signal bars to check speed and latency
        </p>

        <div className="bracketed p-4 sm:p-6">
          <span className="bracket-tr" />
          <span className="bracket-bl" />

          {/* Tall Full-Screen Monitor Preview */}
          <div
            ref={stageRef}
            className="relative mb-4 h-[380px] overflow-hidden rounded-md border border-border bg-[#050608]"
            style={{
              backgroundImage:
                "radial-gradient(460px 240px at 50% 58%, rgba(255, 98, 27, 0.07), transparent 72%)",
            }}
          >
            <div
              className={cn(
                "pointer-events-none absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 font-mono text-xs text-[#8a92a1] transition-opacity duration-200 select-none",
                hasDragged ? "opacity-0" : "opacity-100"
              )}
            >
              Drag the logo or title to any edge
            </div>

            {/* Real RDP Rust Connection Bar (matches crates/app/src/bar.rs & paint.rs) */}
            <div
              ref={barRef}
              role="toolbar"
              aria-label="Full-screen connection bar preview"
              style={{ left: `${coords.left}px`, top: `${coords.top}px` }}
              className={cn(
                "absolute inline-flex touch-none items-center rounded-[10px] border border-[#262626] bg-[#0a0a0a] p-1 font-sans shadow-[0_14px_30px_-8px_rgba(0,0,0,0.75)] select-none",
                vertical ? "flex-col" : "flex-row",
                collapsed && "opacity-60 hover:opacity-100",
                isDragging
                  ? "cursor-grabbing transition-opacity duration-150"
                  : "transition-[left,top,opacity] duration-150 ease-out"
              )}
            >
              {/* Logo drag/collapse handle */}
              <button
                type="button"
                onPointerDown={(e) => onHandlePointerDown(e, true)}
                onPointerMove={onHandlePointerMove}
                onPointerUp={onHandlePointerEnd}
                onPointerCancel={onHandlePointerEnd}
                onClick={() => {
                  if (suppressLogoClick.current) {
                    suppressLogoClick.current = false
                    return
                  }
                  setCollapsed((c) => !c)
                }}
                title="Drag to move or click to collapse"
                aria-label="Collapse or expand connection bar"
                className={cn(
                  "inline-flex size-8 shrink-0 items-center justify-center rounded-md transition-colors hover:bg-white/[0.06]",
                  isDragging ? "cursor-grabbing" : "cursor-grab"
                )}
              >
                <RdpLogo className="size-[19px]" />
              </button>

              {!collapsed && !vertical && (
                <span
                  onPointerDown={(e) => onHandlePointerDown(e, false)}
                  onPointerMove={onHandlePointerMove}
                  onPointerUp={onHandlePointerEnd}
                  onPointerCancel={onHandlePointerEnd}
                  className={cn(
                    "px-2 text-[13px] whitespace-nowrap text-[#fafafa]",
                    isDragging ? "cursor-grabbing" : "cursor-grab"
                  )}
                >
                  studio.example.com
                </span>
              )}

              {!collapsed && (
                <>
                  {/* 4-bar signal button */}
                  <button
                    type="button"
                    onClick={() => setShowRates((r) => !r)}
                    aria-pressed={showRates}
                    title="Toggle transfer rates and latency"
                    aria-label="Toggle transfer rates and latency"
                    className={cn(
                      "inline-flex size-8 shrink-0 items-center justify-center rounded-md transition-colors hover:bg-[#292929] hover:text-[#fafafa]",
                      showRates ? "text-[#fafafa]" : "text-[#a3a3a3]"
                    )}
                  >
                    <span className="inline-flex h-3 items-end gap-[2px]" aria-hidden="true">
                      <i className="block h-[4px] w-[2px] rounded-[0.8px] bg-current" />
                      <i className="block h-[6.5px] w-[2px] rounded-[0.8px] bg-current" />
                      <i className="block h-[9px] w-[2px] rounded-[0.8px] bg-current" />
                      <i className="block h-[12px] w-[2px] rounded-[0.8px] bg-current" />
                    </span>
                  </button>

                  {/* Inline transfer rates and latency */}
                  {showRates && (
                    <button
                      type="button"
                      onClick={() => setShowRates(false)}
                      title="Click to hide rates"
                      className={cn(
                        "inline-flex items-center tabular-nums text-[#fafafa] transition-colors hover:text-white",
                        vertical
                          ? "w-8 flex-col gap-1.5 py-1 text-[9.5px] leading-tight"
                          : "flex-row gap-3 px-2.5 text-[11.5px] whitespace-nowrap"
                      )}
                    >
                      <span
                        className={cn(
                          "inline-flex items-center",
                          vertical ? "flex-col" : "gap-1"
                        )}
                      >
                        <ArrowDown className="size-2.5 text-[#a3a3a3]" />
                        <span>18.4</span>
                        <span className="text-[#a3a3a3]">Mbps</span>
                      </span>
                      <span
                        className={cn(
                          "inline-flex items-center",
                          vertical ? "flex-col" : "gap-1"
                        )}
                      >
                        <ArrowUp className="size-2.5 text-[#a3a3a3]" />
                        <span>1.2</span>
                        <span className="text-[#a3a3a3]">Mbps</span>
                      </span>
                      <span
                        className={cn(
                          "inline-flex items-center",
                          vertical ? "flex-col" : "gap-1"
                        )}
                      >
                        <span className="text-[#a3a3a3]">{probe.src}</span>
                        <span>{probe.ms}</span>
                        <span className="text-[#a3a3a3]">ms</span>
                      </span>
                    </button>
                  )}

                  {/* Pin */}
                  <button
                    type="button"
                    onClick={() => setPinned((p) => !p)}
                    aria-pressed={pinned}
                    title="Pin or unpin toolbar"
                    aria-label="Pin or unpin toolbar"
                    className={cn(
                      "inline-flex size-8 shrink-0 items-center justify-center rounded-md transition-colors hover:bg-[#292929] hover:text-[#fafafa]",
                      pinned ? "text-[#fafafa]" : "text-[#a3a3a3]"
                    )}
                  >
                    <Pin className="size-3.5" />
                  </button>

                  {/* Minimize */}
                  <button
                    type="button"
                    title="Minimize"
                    aria-label="Minimize"
                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-[#a3a3a3] transition-colors hover:bg-[#292929] hover:text-[#fafafa]"
                  >
                    <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
                      <path d="M2 6h8" />
                    </svg>
                  </button>

                  {/* Restore */}
                  <button
                    type="button"
                    title="Restore window"
                    aria-label="Restore window"
                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-[#a3a3a3] transition-colors hover:bg-[#292929] hover:text-[#fafafa]"
                  >
                    <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
                      <rect x="2" y="3.5" width="6.5" height="6.5" rx="0.8" />
                      <path d="M4 3.5V2.3c0-.2.1-.3.3-.3H9.7c.2 0 .3.1.3.3v5.4c0 .2-.1.3-.3.3H8.5" />
                    </svg>
                  </button>

                  {/* Close */}
                  <button
                    type="button"
                    title="Close session"
                    aria-label="Close session"
                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-[#a3a3a3] transition-colors hover:bg-[#ef4444] hover:text-white"
                  >
                    <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round">
                      <path d="m2.5 2.5 7 7m0-7-7 7" />
                    </svg>
                  </button>
                </>
              )}
            </div>
          </div>

          {/* Controls */}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap gap-1.5">
              {(["top", "left", "right", "bottom"] as Edge[]).map((pos) => (
                <Button
                  key={pos}
                  type="button"
                  size="xs"
                  variant="outline"
                  onClick={() => {
                    setEdge(pos)
                    setAlong(0.5)
                  }}
                  className={cn(
                    "font-mono capitalize",
                    edge === pos
                      ? "border-rust bg-rust/15 text-white hover:bg-rust/20"
                      : "border-border bg-transparent text-muted-foreground hover:text-white"
                  )}
                >
                  {pos}
                </Button>
              ))}
            </div>

            <div className="flex flex-wrap gap-1.5">
              <Button
                type="button"
                size="xs"
                variant="outline"
                onClick={() => setCollapsed((c) => !c)}
                className={cn(
                  "font-mono",
                  collapsed
                    ? "border-rust bg-rust/15 text-white"
                    : "border-border bg-transparent text-muted-foreground hover:text-white"
                )}
              >
                {collapsed ? "Expand bar" : "Collapse to logo"}
              </Button>
              <Button
                type="button"
                size="xs"
                variant="outline"
                onClick={() => setProbeIdx((i) => (i + 1) % PROBES.length)}
                className="border-rust bg-rust/15 font-mono text-white hover:bg-rust/20"
              >
                Probe: {probe.src}
              </Button>
            </div>
          </div>

          {/* Shortcuts Grid */}
          <div className="mt-5 grid gap-x-8 border-t border-border pt-3 sm:grid-cols-2">
            {SHORTCUTS.map((item) => (
              <div
                key={item.action}
                className="flex items-center justify-between border-b border-border/70 py-2.5 text-xs text-[#d4d8e2] last:border-b-0 sm:[&:nth-last-child(-n+2)]:border-b-0"
              >
                <span>{item.action}</span>
                <kbd className="border border-white/[0.16] bg-[#07080b] px-2 py-0.5 font-mono text-[10.5px] text-rust-bright">
                  {item.shortcut}
                </kbd>
              </div>
            ))}
          </div>
        </div>
      </div>
    </section>
  )
}
