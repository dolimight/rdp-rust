import { useState } from "react"
import { ArrowRight } from "lucide-react"
import { buttonVariants } from "@/components/ui/button"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { RELEASES_URL, useLatestRelease } from "@/lib/release"
import { cn } from "@/lib/utils"

type Channel = "stable" | "nightly"

const CHANNELS: Record<
  Channel,
  { title: string; description: string; cta: string }
> = {
  stable: {
    title: "Simple per-user Windows installer",
    description:
      "Installs for your account, adds RDP Rust to Open With for .rdp files, and checks GitHub Releases automatically",
    cta: "Download Stable",
  },
  nightly: {
    title: "Early builds with the latest fixes",
    description:
      "Turn on Nightly inside Updates to try upcoming changes, and switch back to Stable whenever you want",
    cta: "View Nightly releases",
  },
}

export function ReleaseSection() {
  const [channel, setChannel] = useState<Channel>("stable")
  const latestRelease = useLatestRelease()
  const info = CHANNELS[channel]
  const isStable = channel === "stable"
  const ctaHref = isStable ? latestRelease.downloadUrl : RELEASES_URL
  const isDirectDownload = isStable && latestRelease.isDirectDownload
  const stableLabel = latestRelease.version
    ? `Stable ${latestRelease.version}`
    : "Stable"
  const ctaLabel =
    isStable && latestRelease.version
      ? `Download Stable ${latestRelease.version}`
      : info.cta

  return (
    <section id="updates" className="py-16 sm:py-20">
      <div className="mx-auto max-w-5xl px-5 sm:px-8">
        <h2 className="mb-2 text-balance text-2xl font-bold tracking-[-0.025em] text-white sm:text-3xl">
          Built-in updates when you want them
        </h2>
        <p className="mb-8 max-w-xl text-sm text-muted-foreground sm:text-base">
          Pick Stable for regular releases or Nightly for early builds without interrupting open desktops
        </p>

        <div
          className="bracketed flex flex-col justify-between gap-6 p-6 sm:flex-row sm:items-center sm:p-7"
          style={{
            background:
              "radial-gradient(380px 180px at 90% 50%, rgba(255, 98, 27, 0.14), transparent 72%), rgba(12, 14, 19, 0.92)",
          }}
        >
          <span className="bracket-tr" />
          <span className="bracket-bl" />

          <div>
            <Tabs
              value={channel}
              onValueChange={(v) => setChannel(v as Channel)}
              className="mb-3"
            >
              <TabsList className="h-8 border border-white/[0.15] bg-[#07080b] p-0.5">
                <TabsTrigger
                  value="stable"
                  className="px-3 font-mono text-xs data-active:bg-foreground data-active:text-background"
                >
                  {stableLabel}
                </TabsTrigger>
                <TabsTrigger
                  value="nightly"
                  className="px-3 font-mono text-xs data-active:bg-foreground data-active:text-background"
                >
                  Nightly
                </TabsTrigger>
              </TabsList>
            </Tabs>

            <h3 className="mb-1.5 text-lg font-bold text-white">{info.title}</h3>
            <p className="max-w-lg text-sm text-muted-foreground">
              {info.description}
            </p>
          </div>

          <a
            href={ctaHref}
            target={isDirectDownload ? undefined : "_blank"}
            rel={isDirectDownload ? undefined : "noopener noreferrer"}
            className={cn(
              buttonVariants({ size: "lg" }),
              "shrink-0 bg-gradient-to-b from-[#ff8f3f] to-[#ff621b] px-5 font-bold text-[#07080b] hover:brightness-110"
            )}
          >
            {ctaLabel}
            <ArrowRight className="size-4" />
          </a>
        </div>
      </div>
    </section>
  )
}
