import { lstatSync, mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import GithubSlugger from "github-slugger"
import MarkdownIt, { type Token } from "markdown-it"
import { renderToStaticMarkup } from "react-dom/server"
import { SiteFooter, SiteHeader } from "../src/site-chrome.tsx"

const markdown = new MarkdownIt({ html: false })
const origin = "https://dort.sh"
const sourcePrefix = "/docs/user/"
const slugPattern = /^[a-z0-9]+(?:-[a-z0-9]+)*$/
const generator = "Dort guide generator"
const marker = `<meta name="generator" content="${generator}"/>`

interface GuideSection {
  readonly title: string
  readonly files: readonly string[]
}

const guideSections: readonly GuideSection[] = [
  { title: "Getting started", files: ["README.md", "getting-started.md", "installation.md", "first-dotfile.md", "another-machine.md"] },
  { title: "Concepts", files: ["repositories.md", "file-modes.md", "concepts-profiles.md", "reviews.md"] },
  { title: "How-to guides", files: ["manage-dotfiles.md", "tools.md", "profiles-and-tools.md", "environment.md", "scripts.md", "commands-generated.md", "secrets.md", "sync.md"] },
  { title: "Reference", files: ["commands.md", "tui.md", "manifest.md", "commands-tools.md", "commands-git.md", "commands-recovery.md"] },
  { title: "Troubleshooting", files: ["safety.md", "recovery.md", "upgrade.md"] },
]

// Keep previously published fragment URLs usable after splitting guide pages.
// When content moved to another page, the old page links to the new guide.
const publishedAnchors: Readonly<Partial<Record<string, Readonly<Record<string, string>>>>> = {
  "README.md": {
    "special-cases": "everyday-tasks",
    "what-works": "how-dort-works",
  },
  "another-machine.md": {
    "choose-what-to-use-here": "select-the-setup-for-this-machine",
    "bring-over-other-parts-of-your-setup": "deploy-other-file-modes",
  },
  "commands.md": {
    "command-reference": "cli-command-reference",
    "overview": "interactive-interface",
    "files-1": "files",
    "generated-files": "generated-files-and-templates",
    "tools": "choose-a-command-group",
  },
  "first-dotfile.md": {
    "manage-your-first-file": "quick-start-your-first-environment",
    "create-the-repository": "1-create-a-repository",
    "adopt-your-file": "3-adopt-the-file",
    "commit-your-settings": "6-commit-your-setup",
  },
  "getting-started.md": {
    "script": "installation",
    "homebrew": "installation",
    "prebuilt-archives": "installation",
    "cargo-or-source": "installation",
    "use-an-existing-repository": "open-dort",
    "tools": "what-would-you-like-to-do",
    "next-steps": "what-would-you-like-to-do",
  },
  "manage-dotfiles.md": {
    "start-with-a-file-in-your-home-folder": "adopt-an-existing-file",
    "start-with-a-file-already-in-the-repository": "add-a-file-already-in-the-repository",
    "edit-or-stop-managing-a-file": "edit-and-verify",
  },
  "profiles-and-tools.md": { "check-or-install-tools": "check-and-install-tools" },
  "commands-tools.md": { "tool-settings": "provider-settings" },
}

markdown.renderer.rules.heading_open = (tokens, index, options, env, renderer) => {
  const id = tokens[index].attrGet("id")
  const aliases = (env as { publishedAnchors?: Readonly<Record<string, string>> }).publishedAnchors ?? {}
  const anchors = Object.entries(aliases)
    .filter(([, target]) => target === id)
    .map(([alias]) => `<span id="${markdown.utils.escapeHtml(alias)}" aria-hidden="true"></span>`)
    .join("")
  return renderer.renderToken(tokens, index, options) + anchors
}

interface GuidePage {
  file: string
  path: `/docs/${string}`
  title: string
  headingIds: Set<string>
  tokens: Token[]
  publishedAnchors: Readonly<Record<string, string>>
}

function readPage(file: string, sourceDir: string): GuidePage {
  const slug = file.slice(0, -3)
  if (file !== "README.md" && !slugPattern.test(slug)) throw new Error(`Invalid guide filename: ${file}`)
  const tokens = markdown.parse(readFileSync(join(sourceDir, file), "utf8"), {})
  const slugger = new GithubSlugger()
  const headingIds = new Set<string>()
  let title = ""

  for (const [index, heading] of tokens.entries()) {
    if (heading.type !== "heading_open") continue
    const text = (tokens[index + 1].children ?? [])
      .filter((child) => child.type === "text" || child.type === "code_inline" || child.type === "image")
      .map((child) => child.content)
      .join("")
    const id = slugger.slug(text)
    heading.attrSet("id", id)
    headingIds.add(id)
    if (heading.tag === "h1") {
      if (title) throw new Error(`Multiple titles in ${file}`)
      title = text
    }
  }

  if (!title) throw new Error(`Missing title in ${file}`)
  const aliases = publishedAnchors[file] ?? {}
  for (const [alias, target] of Object.entries(aliases)) {
    if (!slugPattern.test(alias) || headingIds.has(alias) || !headingIds.has(target)) {
      throw new Error(`Invalid published heading alias in ${file}: ${alias} → ${target}`)
    }
  }
  for (const alias of Object.keys(aliases)) headingIds.add(alias)
  return { file, path: file === "README.md" ? "/docs/" : `/docs/${slug}/`, title, headingIds, tokens, publishedAnchors: aliases }
}

function rewriteLinks(page: GuidePage, pages: ReadonlyMap<string, GuidePage>) {
  for (const token of page.tokens) {
    for (const child of token.children ?? []) {
      if (child.type !== "link_open") continue
      const href = String(child.attrGet("href") ?? "")
      const url = new URL(href, `${origin}${sourcePrefix}${page.file}`)
      if (url.origin !== origin) continue
      if (url.pathname === "/" && !url.hash) {
        child.attrSet("href", `/${url.search}`)
        continue
      }

      const path = decodeURIComponent(url.pathname)
      const target = path.startsWith(sourcePrefix)
        ? pages.get(path.slice(sourcePrefix.length))
        : [...pages.values()].find((entry) => entry.path === path)
      if (!target || (url.hash && !target.headingIds.has(decodeURIComponent(url.hash.slice(1))))) {
        throw new Error(`Broken guide link in ${page.file}: ${href}`)
      }
      child.attrSet("href", href.startsWith("#") ? href : `${target.path}${url.search}${url.hash}`)
    }
  }
}

function guideHtml(page: GuidePage, sections: readonly { title: string; pages: readonly GuidePage[] }[]) {
  const nav = (location: "sidebar" | "menu") => (
    <nav className="guide-nav" aria-label="User guide">
      {sections.map((section, index) => {
        const label = `guide-${location}-section-${index}`
        return (
          <section className="guide-section" aria-labelledby={label} key={section.title}>
            <h2 id={label}>{section.title}</h2>
            <ul>
              {section.pages.map(({ path, title }) => (
                <li key={path}><a href={path} aria-current={path === page.path ? "page" : undefined}>{title}</a></li>
              ))}
            </ul>
          </section>
        )
      })}
    </nav>
  )

  return "<!doctype html>\n" + renderToStaticMarkup(
    <html lang="en">
      <head>
        <meta charSet="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <meta name="theme-color" content="#f6f4ed" />
        <meta name="generator" content={generator} />
        <title>{`${page.title} | Dort`}</title>
        <meta name="description" content={`Dort user guide: ${page.title}.`} />
        <link rel="canonical" href={`${origin}${page.path}`} />
        <link rel="icon" href="/dort.svg" type="image/svg+xml" />
        <link rel="stylesheet" href="/src/site.css" />
      </head>
      <body>
        <a className="skip-link" href="#main">Skip to content</a>
        <SiteHeader />
        <div className="container guide-layout">
          <div className="guide-sidebar">
            <p className="eyebrow">Documentation</p>
            {nav("sidebar")}
          </div>
          <details className="guide-menu">
            <summary>Browse the user guide</summary>
            {nav("menu")}
          </details>
          <main id="main" tabIndex={-1}>
            <article className="guide-article" dangerouslySetInnerHTML={{ __html: markdown.renderer.render(page.tokens, markdown.options, { publishedAnchors: page.publishedAnchors }) }} />
          </main>
        </div>
        <SiteFooter />
      </body>
    </html>,
  ) + "\n"
}

function ensureDir(path: string) {
  if (!lstatSync(path, { throwIfNoEntry: false })) mkdirSync(path)
  if (!lstatSync(path).isDirectory()) throw new Error(`Not a generated guide directory: ${path}`)
}

export function generateGuide(siteDir: string) {
  const sourceDir = join(siteDir, "../docs/user")
  const outputDir = join(siteDir, "docs")
  const files = new Set(readdirSync(sourceDir, { withFileTypes: true })
    .filter((entry) => entry.isFile() && entry.name.endsWith(".md"))
    .map(({ name }) => name))
  const listed = guideSections.flatMap(({ files }) => files)
  const listedFiles = new Set(listed)
  if (listedFiles.size !== listed.length) throw new Error("Duplicate files in guideSections")
  const missing = listed.filter((file) => !files.has(file))
  if (missing.length) throw new Error(`Guide pages missing from docs/user: ${missing.join(", ")}`)
  const unlisted = [...files].filter((file) => !listedFiles.has(file))
  if (unlisted.length) throw new Error(`Add docs/user pages to guideSections: ${unlisted.sort().join(", ")}`)

  const sections = guideSections.map(({ title, files }) => ({ title, pages: files.map((file) => readPage(file, sourceDir)) }))
  const pages = sections.flatMap(({ pages }) => pages)
  const index = new Map(pages.map((page) => [page.file, page]))
  for (const page of pages) rewriteLinks(page, index)

  ensureDir(outputDir)
  const entries = pages.map((page) => {
    const dir = join(outputDir, page.path.slice("/docs/".length))
    ensureDir(dir)
    const entry = join(dir, "index.html")
    const stat = lstatSync(entry, { throwIfNoEntry: false })
    if (stat && !stat.isFile()) throw new Error(`Not a generated guide file: ${entry}`)
    const previous = stat ? readFileSync(entry, "utf8") : ""
    if (stat && !previous.includes(marker)) throw new Error(`Refusing to overwrite ${entry}`)
    const html = guideHtml(page, sections)
    if (previous !== html) writeFileSync(entry, html)
    return entry
  })

  for (const dir of readdirSync(outputDir, { withFileTypes: true })) {
    if (!dir.isDirectory() || !slugPattern.test(dir.name)) continue
    const entry = join(outputDir, dir.name, "index.html")
    if (entries.includes(entry) || !lstatSync(entry, { throwIfNoEntry: false })?.isFile()) continue
    if (readFileSync(entry, "utf8").includes(marker)) unlinkSync(entry)
  }

  return entries
}
