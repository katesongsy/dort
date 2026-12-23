import { join } from "node:path"
import { fileURLToPath } from "node:url"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig } from "vite"
import { generateComparison } from "./scripts/compare.tsx"
import { generateGuide } from "./scripts/guide.tsx"

const siteDir = fileURLToPath(new URL(".", import.meta.url))

export default defineConfig({
  appType: "mpa",
  plugins: [react(), tailwindcss()],
  build: {
    rolldownOptions: {
      input: [join(siteDir, "index.html"), ...generateGuide(siteDir), generateComparison(siteDir)],
    },
  },
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
})
