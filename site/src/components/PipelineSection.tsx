import { useState } from "react"
import { Badge } from "@/components/ui/badge"
import { cn } from "@/lib/utils"

type StageId = "launcher" | "connection" | "graphics" | "sessions"

interface Stage {
  id: StageId
  step: string
  name: string
  sub: string
  title: string
  detail: string
  badge: string
}

const STAGES: Stage[] = [
  {
    id: "launcher",
    step: "01",
    name: "Launcher",
    sub: "Saved hosts and .rdp files",
    title: "Launcher",
    detail:
      "Remembers your recent computers, opens .rdp files directly, and tries a direct connection before falling back to a gateway",
    badge: "GPUI NATIVE",
  },
  {
    id: "connection",
    step: "02",
    name: "Connection",
    sub: "Rust engine and gateway",
    title: "Connection",
    detail:
      "Memory-safe Rust engine with fast input handling, full-duplex gateway support, and automatic certificate checks",
    badge: "IRONRDP",
  },
  {
    id: "graphics",
    step: "03",
    name: "Graphics",
    sub: "Direct3D 11 GPU updates",
    title: "Graphics",
    detail:
      "Keeps your remote screen in one GPU texture and uploads only the areas that changed for crisp text and smooth scaling",
    badge: "DIRECT3D 11",
  },
  {
    id: "sessions",
    step: "04",
    name: "Sessions",
    sub: "Isolated Windows apps",
    title: "Sessions",
    detail:
      "Every desktop runs in its own Windows process with 1-second reconnects and a movable full-screen toolbar",
    badge: "ISOLATED",
  },
]

export function PipelineSection() {
  const [selected, setSelected] = useState<StageId>("graphics")
  const current = STAGES.find((s) => s.id === selected) ?? STAGES[2]

  return (
    <section id="how-it-works" className="border-b border-border py-16 sm:py-20">
      <div className="mx-auto max-w-5xl px-5 sm:px-8">
        <h2 className="mb-2 text-balance text-2xl font-bold tracking-[-0.025em] text-white sm:text-3xl">
          Built for speed from start to finish
        </h2>
        <p className="mb-8 max-w-xl text-sm text-muted-foreground sm:text-base">
          Click any step to see how RDP Rust connects and draws your remote screen
        </p>

        <div className="bracketed p-5 sm:p-6">
          <span className="bracket-tr" />
          <span className="bracket-bl" />

          <div className="mb-4 flex items-center justify-between font-mono text-[11px] text-[#8a92a1]">
            <span>HOW A SESSION RUNS</span>
            <span className="text-rust-bright">CLICK A STEP</span>
          </div>

          <div
            role="tablist"
            aria-label="How it works steps"
            className="mb-5 grid grid-cols-2 gap-3 sm:grid-cols-4"
          >
            {STAGES.map((stage) => {
              const active = stage.id === selected
              return (
                <button
                  key={stage.id}
                  id={`pipe-tab-${stage.id}`}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  aria-controls="pipe-tabpanel"
                  onClick={() => setSelected(stage.id)}
                  className={cn(
                    "border p-3.5 text-left transition-colors",
                    active
                      ? "border-rust bg-gradient-to-b from-rust/15 to-[#0a0c10]"
                      : "border-border bg-[#090b0f] hover:border-[#ffac49]/45"
                  )}
                >
                  <div className="mb-1.5 font-mono text-[10px] tabular-nums text-rust-bright">
                    {stage.step}
                  </div>
                  <div className="mb-0.5 text-sm font-semibold text-white">
                    {stage.name}
                  </div>
                  <div className="text-xs text-muted-foreground">{stage.sub}</div>
                </button>
              )
            })}
          </div>

          <div
            id="pipe-tabpanel"
            role="tabpanel"
            aria-labelledby={`pipe-tab-${current.id}`}
            className="flex flex-col justify-between gap-4 border-t border-border pt-4 sm:flex-row sm:items-center"
          >
            <p className="text-sm text-[#d4d8e2]">
              <strong className="font-semibold text-white">{current.title}: </strong>
              {current.detail}
            </p>
            <Badge
              variant="outline"
              className="w-fit shrink-0 rounded-none border-emerald-400/35 bg-emerald-400/10 px-2.5 py-1 font-mono text-[10.5px] text-emerald-400"
            >
              {current.badge}
            </Badge>
          </div>
        </div>
      </div>
    </section>
  )
}
