import { useEffect, useRef, useState } from "react"
import { ArrowDown } from "lucide-react"
import { Button, buttonVariants } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { RdpLogo } from "@/components/RdpLogo"
import { useLatestRelease } from "@/lib/release"
import { cn } from "@/lib/utils"

type LauncherTab = "general" | "gateway" | "display" | "security"

interface Chapter {
  label: string
  pct: number
  titleStart: string
  titleAccent: string
  description: string
  meta: string[]
  pane: LauncherTab
}

const CHAPTERS: Chapter[] = [
  {
    label: "Launcher",
    pct: 0,
    titleStart: "Fast remote desktop ",
    titleAccent: "for Windows",
    description:
      "Try the interactive launcher, pick a recent computer, or scroll down to see how it works",
    meta: ["Native Windows x64", "Direct3D 11", "Open source"],
    pane: "general",
  },
  {
    label: "Security",
    pct: 34,
    titleStart: "Safer hosts with ",
    titleAccent: "certificate pinning",
    description:
      "Trusted private certificates are remembered per computer so you get a clear warning if one ever changes",
    meta: ["Cert pinning", "Credential Manager", "Isolated sessions"],
    pane: "security",
  },
  {
    label: "Gateway",
    pct: 68,
    titleStart: "Direct first, ",
    titleAccent: "gateway when needed",
    description:
      "Connect straight to your computer when on the same network and fall back to your RD Gateway automatically",
    meta: ["Gateway Fallback", "Full-duplex tunnel", "1s reconnect"],
    pane: "gateway",
  },
  {
    label: "Graphics",
    pct: 100,
    titleStart: "Crisp pixels on ",
    titleAccent: "Direct3D 11",
    description:
      "Updates only the parts of the screen that changed so text stays sharp and windows resize smoothly",
    meta: ["GPU updates", "32-bit color", "Dynamic resize"],
    pane: "display",
  },
]

const RECENT_HOSTS = [
  "studio.example.com",
  "build.example.com",
  "office.example.com",
]

export function HeroWalkthrough() {
  const trackRef = useRef<HTMLElement>(null)
  const hostInputRef = useRef<HTMLInputElement>(null)

  const [scrollPct, setScrollPct] = useState(0)
  const [chapterIdx, setChapterIdx] = useState(0)
  const [activeTab, setActiveTab] = useState<LauncherTab>("general")
  const [reducedMotion, setReducedMotion] = useState(false)
  const latestRelease = useLatestRelease()

  // Interactive launcher state
  const [host, setHost] = useState("studio.example.com")
  const [username, setUsername] = useState("alex")
  const [gateway, setGateway] = useState("gateway.example.com")
  const [askPassword, setAskPassword] = useState(false)
  const [gatewayFallback, setGatewayFallback] = useState(true)
  const [dynamicResize, setDynamicResize] = useState(true)
  const [status, setStatus] = useState<{ text: string; error?: boolean }>({ text: "" })

  useEffect(() => {
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)")
    setReducedMotion(mq.matches)
    const onChange = (e: MediaQueryListEvent) => setReducedMotion(e.matches)
    mq.addEventListener("change", onChange)
    return () => mq.removeEventListener("change", onChange)
  }, [])

  useEffect(() => {
    const onScroll = () => {
      const el = trackRef.current
      if (!el) return
      const rect = el.getBoundingClientRect()
      const scrollable = el.offsetHeight - window.innerHeight
      if (scrollable <= 0) return
      const raw = (-rect.top / scrollable) * 100
      const clamped = Math.max(0, Math.min(100, raw))
      setScrollPct(clamped)

      const nextIdx =
        clamped < 25 ? 0 : clamped < 56 ? 1 : clamped < 84 ? 2 : 3
      setChapterIdx((prev) => {
        if (prev !== nextIdx) {
          setActiveTab(CHAPTERS[nextIdx].pane)
        }
        return nextIdx
      })
    }

    onScroll()
    window.addEventListener("scroll", onScroll, { passive: true })
    return () => window.removeEventListener("scroll", onScroll)
  }, [])

  const jumpToPct = (pct: number) => {
    const el = trackRef.current
    if (!el) return
    const scrollable = Math.max(0, el.offsetHeight - window.innerHeight)
    const top = el.offsetTop + (pct / 100) * scrollable
    window.scrollTo({ top, behavior: reducedMotion ? "auto" : "smooth" })
    setScrollPct(pct)
    const nextIdx = pct < 25 ? 0 : pct < 56 ? 1 : pct < 84 ? 2 : 3
    setChapterIdx(nextIdx)
    setActiveTab(CHAPTERS[nextIdx].pane)
  }

  const handleConnect = () => {
    const trimmed = host.trim()
    if (!trimmed) {
      setStatus({ text: "Enter a computer address", error: true })
      hostInputRef.current?.focus()
      return
    }
    setStatus({ text: `Spawning PID for ${trimmed}`, error: false })
  }

  const chapter = CHAPTERS[chapterIdx]
  const rotY = -10 + (scrollPct / 100) * 14
  const rotX = 6 - (scrollPct / 100) * 7
  const scale = 0.965 + Math.sin((scrollPct / 100) * Math.PI) * 0.04

  return (
    <section
      id="launcher"
      ref={trackRef}
      className="relative border-b border-border lg:min-h-[210vh]"
      style={{
        background:
          "radial-gradient(640px 280px at 50% 0%, rgba(255, 98, 27, 0.16), transparent 72%)",
      }}
    >
      <div className="mx-auto flex max-w-5xl flex-col justify-between px-5 py-10 sm:px-8 lg:sticky lg:top-14 lg:h-[calc(100vh-3.5rem)] lg:py-10">
        <div className="grid flex-1 items-center gap-10 lg:grid-cols-[0.92fr_1.18fr]">
          {/* Left Copy Column */}
          <div>
            <h1 className="mb-4 text-balance text-4xl font-bold tracking-[-0.03em] text-white sm:text-5xl">
              {chapter.titleStart}
              <span className="text-rust-bright">{chapter.titleAccent}</span>
            </h1>

            <p className="mb-7 max-w-md text-sm leading-relaxed text-muted-foreground sm:text-base">
              {chapter.description}
            </p>

            <div className="mb-6 flex flex-wrap items-center gap-3">
              <a
                href={latestRelease.downloadUrl}
                target={latestRelease.isDirectDownload ? undefined : "_blank"}
                rel={latestRelease.isDirectDownload ? undefined : "noopener noreferrer"}
                className={cn(
                  buttonVariants({ size: "lg" }),
                  "bg-gradient-to-b from-[#ff8f3f] to-[#ff621b] px-5 font-bold text-[#07080b] hover:brightness-110"
                )}
              >
                Download
              </a>

              <a
                href="#how-it-works"
                className={cn(
                  buttonVariants({ variant: "outline", size: "lg" }),
                  "border-border/90 bg-white/[0.03] px-4 text-foreground hover:border-[#ffac49]/50 hover:bg-white/[0.06]"
                )}
              >
                How it works
                <ArrowDown className="size-3.5" />
              </a>
            </div>

            <div className="flex flex-wrap gap-x-5 gap-y-2 font-mono text-xs text-[#8a92a1]">
              {chapter.meta.map((item) => (
                <span key={item} className="inline-flex items-center gap-2">
                  <i className="inline-block size-1.5 rounded-full bg-rust" />
                  {item}
                </span>
              ))}
            </div>
          </div>

          {/* Right 3D Interactive Launcher Stage */}
          <div
            className="relative flex min-h-[370px] items-center justify-center py-6"
            style={{ perspective: "1000px" }}
          >
            {/* VoidZero architectural framing crosshair */}
            <div className="pointer-events-none absolute inset-0 border border-dashed border-white/[0.09]">
              <span className="absolute -top-px -left-px size-2 border-t-[1.5px] border-l-[1.5px] border-rust" />
              <span className="absolute -top-px -right-px size-2 border-t-[1.5px] border-r-[1.5px] border-rust" />
              <span className="absolute -bottom-px -left-px size-2 border-b-[1.5px] border-l-[1.5px] border-rust" />
              <span className="absolute -bottom-px -right-px size-2 border-b-[1.5px] border-r-[1.5px] border-rust" />
            </div>

            {/* Interactive Native RDP Rust Launcher Window */}
            <div
              className="w-full max-w-[430px] overflow-hidden rounded-[10px] border border-white/[0.18] bg-[#0d0e12] shadow-[0_28px_60px_-12px_rgba(0,0,0,0.82),0_10px_24px_-8px_rgba(0,0,0,0.55)] transition-transform duration-150 ease-out select-none"
              style={
                reducedMotion
                  ? undefined
                  : {
                      transform: `rotateY(${rotY.toFixed(1)}deg) rotateX(${rotX.toFixed(1)}deg) scale(${scale.toFixed(3)})`,
                    }
              }
            >
              {/* Win32 Dark Titlebar */}
              <div className="flex h-8 items-center justify-between border-b border-white/[0.06] bg-[#090a0d] px-3 text-xs text-[#e4e7ee]">
                <div className="flex items-center gap-2 font-medium">
                  <RdpLogo className="size-3.5" />
                  <span>RDP Rust</span>
                </div>
                <div className="flex items-center gap-3 text-[#8a92a1]" aria-hidden="true">
                  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
                    <path d="M2 6h8" />
                  </svg>
                  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
                    <rect x="2.2" y="2.2" width="7.6" height="7.6" rx="1" />
                  </svg>
                  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3">
                    <path d="m2.5 2.5 7 7m0-7-7 7" />
                  </svg>
                </div>
              </div>

              {/* Launcher Body */}
              <div className="p-3.5">
                <div className="mb-3 flex gap-2">
                  <Input
                    ref={hostInputRef}
                    value={host}
                    onChange={(e) => {
                      setHost(e.target.value)
                      if (status.error && e.target.value.trim()) {
                        setStatus({ text: "" })
                      }
                    }}
                    placeholder="computer or host:port"
                    aria-label="Computer address"
                    aria-invalid={status.error ? true : undefined}
                    className="h-9 flex-1 rounded-md border-white/20 bg-[#14161c] text-xs text-white caret-[#ffac49] focus-visible:border-[#ffac49]"
                  />
                  <Button
                    type="button"
                    onClick={handleConnect}
                    className="h-9 rounded-md bg-[#f3f5f8] px-4 text-xs font-semibold text-[#090a0d] hover:bg-[#ffac49]"
                  >
                    Connect
                  </Button>
                </div>

                <Tabs
                  value={activeTab}
                  onValueChange={(v) => setActiveTab(v as LauncherTab)}
                  className="gap-3"
                >
                  <TabsList
                    variant="line"
                    className="h-7 w-full justify-start gap-3 border-b border-white/[0.09] px-0"
                  >
                    <TabsTrigger value="general" className="flex-none px-0 pb-2 text-[11px]">
                      General
                    </TabsTrigger>
                    <TabsTrigger value="gateway" className="flex-none px-0 pb-2 text-[11px]">
                      Gateway
                    </TabsTrigger>
                    <TabsTrigger value="display" className="flex-none px-0 pb-2 text-[11px]">
                      Display
                    </TabsTrigger>
                    <TabsTrigger value="security" className="flex-none px-0 pb-2 text-[11px]">
                      Security
                    </TabsTrigger>
                  </TabsList>

                  <TabsContent value="general" className="min-h-[132px] space-y-2.5 text-xs">
                    <div className="flex items-center justify-between gap-2">
                      <label htmlFor="launcher-user" className="text-[11px] text-[#d4d8e2]">
                        User name
                      </label>
                      <Input
                        id="launcher-user"
                        value={username}
                        onChange={(e) => setUsername(e.target.value)}
                        className="h-7 w-[64%] rounded border-white/[0.13] bg-[#14161c] text-[11px] text-white"
                      />
                    </div>

                    <div className="flex items-center gap-2.5">
                      <Switch
                        id="ask-pw"
                        size="sm"
                        checked={askPassword}
                        onCheckedChange={setAskPassword}
                        className="data-checked:bg-[#ff621b]"
                      />
                      <label htmlFor="ask-pw" className="cursor-pointer text-[11px] text-[#d4d8e2]">
                        Always ask for the password
                      </label>
                    </div>

                    <div>
                      <div className="mb-1 text-[10px] text-[#8a92a1]">Recent</div>
                      <div className="flex flex-col gap-1">
                        {RECENT_HOSTS.map((item) => (
                          <button
                            key={item}
                            type="button"
                            onClick={() => {
                              setHost(item)
                              setStatus({ text: `Selected ${item}`, error: false })
                            }}
                            className="flex min-h-6 items-center rounded px-1.5 py-1 text-left text-[11px] text-[#e4e7ee] transition-colors hover:bg-white/[0.08] hover:text-[#ffac49]"
                          >
                            {item}
                          </button>
                        ))}
                      </div>
                    </div>
                  </TabsContent>

                  <TabsContent value="gateway" className="min-h-[132px] space-y-2.5 text-xs">
                    <div className="flex items-center justify-between gap-2">
                      <label htmlFor="launcher-gw" className="text-[11px] text-[#d4d8e2]">
                        Gateway server
                      </label>
                      <Input
                        id="launcher-gw"
                        value={gateway}
                        onChange={(e) => setGateway(e.target.value)}
                        className="h-7 w-[64%] rounded border-white/[0.13] bg-[#14161c] text-[11px] text-white"
                      />
                    </div>

                    <div className="flex items-center gap-2.5">
                      <Switch
                        id="gw-fallback"
                        size="sm"
                        checked={gatewayFallback}
                        onCheckedChange={setGatewayFallback}
                        className="data-checked:bg-[#ff621b]"
                      />
                      <label htmlFor="gw-fallback" className="cursor-pointer text-[11px] text-[#d4d8e2]">
                        Direct first, fallback to gateway
                      </label>
                    </div>

                    <p className="pt-1 text-[11px] leading-relaxed text-muted-foreground">
                      Tries a <strong className="font-semibold text-rust-bright">direct connection first</strong>, then switches to your gateway automatically
                    </p>
                  </TabsContent>

                  <TabsContent value="display" className="min-h-[132px] space-y-2.5 text-xs">
                    <div className="flex items-center justify-between gap-2">
                      <label htmlFor="launcher-gfx" className="text-[11px] text-[#d4d8e2]">
                        Graphics
                      </label>
                      <Input
                        id="launcher-gfx"
                        value="Direct3D 11 GPU"
                        readOnly
                        className="h-7 w-[64%] rounded border-white/[0.13] bg-[#14161c] text-[11px] text-white"
                      />
                    </div>

                    <div className="flex items-center gap-2.5">
                      <Switch
                        id="dyn-resize"
                        size="sm"
                        checked={dynamicResize}
                        onCheckedChange={setDynamicResize}
                        className="data-checked:bg-[#ff621b]"
                      />
                      <label htmlFor="dyn-resize" className="cursor-pointer text-[11px] text-[#d4d8e2]">
                        Dynamic resize and 32-bit color
                      </label>
                    </div>

                    <p className="pt-1 text-[11px] leading-relaxed text-muted-foreground">
                      Updates <strong className="font-semibold text-rust-bright">only the parts that change</strong> on screen for crisp text and smooth scaling
                    </p>
                  </TabsContent>

                  <TabsContent value="security" className="min-h-[132px] space-y-2.5 text-xs">
                    <div className="flex items-center justify-between gap-2">
                      <label htmlFor="launcher-cert" className="text-[11px] text-[#d4d8e2]">
                        Certificates
                      </label>
                      <Input
                        id="launcher-cert"
                        value="Remembered per computer"
                        readOnly
                        className="h-7 w-[64%] rounded border-white/[0.13] bg-[#14161c] text-[11px] text-white"
                      />
                    </div>

                    <div className="flex items-center justify-between gap-2">
                      <label htmlFor="launcher-cred" className="text-[11px] text-[#d4d8e2]">
                        Passwords
                      </label>
                      <Input
                        id="launcher-cred"
                        value="Windows Credential Manager"
                        readOnly
                        className="h-7 w-[64%] rounded border-white/[0.13] bg-[#14161c] text-[11px] text-white"
                      />
                    </div>

                    <p className="pt-1 text-[11px] leading-relaxed text-muted-foreground">
                      Shows a <strong className="font-semibold text-rust-bright">strong warning</strong> if a known computer ever changes its certificate
                    </p>
                  </TabsContent>
                </Tabs>

                <div className="mt-3 flex items-center justify-between gap-2 border-t border-white/[0.07] pt-2.5">
                  <div className="flex gap-1.5">
                    {[
                      { label: "Open", msg: "Opened .rdp picker" },
                      { label: "Save", msg: "Profile saved" },
                      { label: "Save as", msg: "Saved as .rdp" },
                    ].map((action) => (
                      <button
                        key={action.label}
                        type="button"
                        onClick={() => setStatus({ text: action.msg, error: false })}
                        className="min-h-6 rounded border border-white/[0.13] bg-[#16181f] px-2.5 py-1 text-[10.5px] text-[#d4d8e2] transition-colors hover:border-white/30 hover:text-white"
                      >
                        {action.label}
                      </button>
                    ))}
                  </div>
                  <span
                    role="status"
                    aria-live="polite"
                    className={cn(
                      "truncate font-mono text-[10px]",
                      status.error ? "text-red-400" : "text-emerald-400"
                    )}
                  >
                    {status.text}
                  </span>
                </div>
              </div>
            </div>

            {/* Scroll-revealed callout chips */}
            <div
              className={cn(
                "pointer-events-none absolute top-3 right-3 border border-rust/55 bg-[#090a0e]/95 px-2.5 py-1 font-mono text-[10px] tabular-nums text-foreground shadow-lg transition-all duration-200",
                scrollPct >= 25 ? "translate-y-0 opacity-100" : "translate-y-2 opacity-0"
              )}
            >
              <b className="text-[#ffac49]">GPU</b> ONLY CHANGED PIXELS
            </div>

            <div
              className={cn(
                "pointer-events-none absolute bottom-3 left-3 border border-rust/55 bg-[#090a0e]/95 px-2.5 py-1 font-mono text-[10px] tabular-nums text-foreground shadow-lg transition-all duration-200",
                scrollPct >= 65 ? "translate-y-0 opacity-100" : "translate-y-2 opacity-0"
              )}
            >
              <b className="text-[#ffac49]">1s</b> FAST RECONNECT
            </div>
          </div>
        </div>

        {/* Bottom Walkthrough Chapter Rail */}
        <div className="mt-6 flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
          <div className="flex flex-wrap gap-1.5">
            {CHAPTERS.map((item, idx) => (
              <button
                key={item.label}
                type="button"
                onClick={() => jumpToPct(item.pct)}
                className={cn(
                  "rounded border px-2.5 py-1 font-mono text-[11px] transition-colors",
                  idx === chapterIdx
                    ? "border-rust bg-rust/15 text-white"
                    : "border-border text-muted-foreground hover:border-white/25 hover:text-white"
                )}
              >
                {item.label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-2.5 font-mono text-[11px] tabular-nums text-rust-bright">
            <input
              type="range"
              min={0}
              max={100}
              value={Math.round(scrollPct)}
              onChange={(e) => jumpToPct(Number(e.target.value))}
              aria-label="Walkthrough scroll position"
              className="w-28 cursor-pointer accent-[#ff621b]"
            />
            <span className="w-8 text-right">{Math.round(scrollPct)}%</span>
          </div>
        </div>
      </div>
    </section>
  )
}
