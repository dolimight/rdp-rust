export interface FaqItem {
  question: string
  answer: string
}

export const FAQ_ITEMS: FaqItem[] = [
  {
    question: "How is RDP Rust different from Windows Remote Desktop (mstsc)",
    answer:
      "RDP Rust draws changed screen areas on Direct3D 11, runs every session in its own Windows process, retries dropped connections every second instead of waiting ten, pins accepted server certificates per host, and includes a movable full-screen toolbar with live speed and latency",
  },
  {
    question: "Does RDP Rust work with RD Gateway and existing .rdp files",
    answer:
      "Yes, setup registers RDP Rust under Open With for .rdp files, supports direct connections and RD Gateway, and can try direct first before falling back to your gateway automatically",
  },
  {
    question: "Where are saved passwords and settings stored",
    answer:
      "Saved passwords stay in Windows Credential Manager, connection preferences and recent computers live in %APPDATA%\\rdp-rust, and diagnostic logs stay locally in %LOCALAPPDATA%\\rdp-rust",
  },
  {
    question: "How do in-app updates work",
    answer:
      "Open Updates in the launcher to pick Stable or Nightly releases from GitHub Releases without signing in, while open remote desktop sessions never poll for updates",
  },
]
