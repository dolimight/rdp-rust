import { useEffect, useState } from "react"

export const RELEASES_URL = "https://github.com/dolimight/rdp-rust/releases"
export const LATEST_RELEASE_URL = `${RELEASES_URL}/latest`

const LATEST_API_URL =
  "https://api.github.com/repos/dolimight/rdp-rust/releases/latest"
const DOWNLOAD_PREFIX = `${RELEASES_URL}/download/`

export interface LatestRelease {
  version: string | null
  downloadUrl: string
  isDirectDownload: boolean
}

const FALLBACK: LatestRelease = {
  version: null,
  downloadUrl: LATEST_RELEASE_URL,
  isDirectDownload: false,
}

declare global {
  interface Window {
    __rdpRustLatestRelease?: Promise<LatestRelease>
  }
}

export function fetchLatestRelease(): Promise<LatestRelease> {
  if (typeof window === "undefined") {
    return Promise.resolve(FALLBACK)
  }

  if (!window.__rdpRustLatestRelease) {
    window.__rdpRustLatestRelease = fetch(LATEST_API_URL, {
      headers: { Accept: "application/vnd.github+json" },
    })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data || typeof data !== "object") return FALLBACK
        const assets = Array.isArray(data.assets) ? data.assets : []
        const installer = assets.find(
          (asset: unknown): asset is { name: string; browser_download_url: string } =>
            typeof asset === "object" &&
            asset !== null &&
            typeof (asset as { name?: unknown }).name === "string" &&
            typeof (asset as { browser_download_url?: unknown }).browser_download_url ===
              "string" &&
            (asset as { name: string }).name.endsWith("-setup.exe") &&
            (asset as { browser_download_url: string }).browser_download_url.startsWith(
              DOWNLOAD_PREFIX
            )
        )

        const version =
          typeof data.tag_name === "string" && /^v\d+\.\d+\.\d+$/.test(data.tag_name)
            ? data.tag_name
            : null

        if (!installer) {
          return { ...FALLBACK, version }
        }

        return {
          version,
          downloadUrl: installer.browser_download_url,
          isDirectDownload: true,
        }
      })
      .catch(() => FALLBACK)
  }

  return window.__rdpRustLatestRelease
}

export function useLatestRelease(): LatestRelease {
  const [release, setRelease] = useState<LatestRelease>(FALLBACK)

  useEffect(() => {
    let active = true
    fetchLatestRelease().then((resolved) => {
      if (active) setRelease(resolved)
    })
    return () => {
      active = false
    }
  }, [])

  return release
}
