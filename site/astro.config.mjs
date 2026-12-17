// @ts-check

import tailwindcss from "@tailwindcss/vite"
import { defineConfig } from "astro/config"
import react from "@astrojs/react"
import sitemap from "@astrojs/sitemap"

export default defineConfig({
  site: process.env.SITE_URL ?? "https://rdp-rust.wjochman.dev",
  build: {
    inlineStylesheets: "always",
  },
  vite: {
    plugins: [tailwindcss()],
  },
  integrations: [
    react(),
    sitemap({
      filter: (page) => !/\/(404|500)(\/|\.html)?$/.test(new URL(page).pathname),
    }),
  ],
})
