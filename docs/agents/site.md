# Marketing Website (`site/`)

The website (`https://rdp-rust.wjochman.dev`) is a static **Astro + React + shadcn/ui** site in `site/`, deployed to Cloudflare Workers via `.github/workflows/site.yml` on pushes to `main`.

## Commands

```powershell
Set-Location site
pnpm install          # pnpm 12 (see package.json / site.yml)
pnpm dev              # local dev server
pnpm build            # outputs static files to site/dist/
```

## Key Files

- `site/src/layouts/Layout.astro` — reads `softwareVersion` dynamically from `../Cargo.toml` so JSON-LD metadata stays in sync with Rust releases.
- `site/src/lib/release.ts` — fetches the latest GitHub Release once per page load and resolves the direct `*-setup.exe` installer URL, strictly validating the URL prefix (`https://github.com/dolimight/rdp-rust/releases/download/`) and falling back to `/releases/latest`.
- `site/src/components/SiteHeader.astro` — top nav with **Install now** direct download CTA.
- `site/src/components/HeroWalkthrough.tsx` — hero showcase and download button.
- `site/src/components/ReleaseSection.tsx` — release download cards & checksum links.
- `site/src/pages/404.astro`, `site/src/pages/500.astro` — custom error screens wired to Cloudflare routing.

## Guardrails

- Keep all download URLs validated against the official repository release prefix.
- Always run `pnpm build` in `site/` before committing site changes or tagging a release.
