import { ArrowUpRight } from "lucide-react"

export const links = {
  github: "https://github.com/katesongsy/dort",
  guide: "/docs/",
  compare: "/compare/",
  quickStart: "/docs/getting-started/",
  releases: "https://github.com/katesongsy/dort/releases",
} as const

export function SiteHeader({ currentPage }: { currentPage?: "compare" } = {}) {
  return (
    <header className="site-header">
      <div className="container header-content">
        <a className="brand" href="/">
          <img src="/dort.svg" width="32" height="32" alt="" />
          Dort
        </a>
        <nav className="nav-links" aria-label="Main navigation">
          <a href={links.guide}>Guide</a>
          <a href={links.compare} aria-current={currentPage === "compare" ? "page" : undefined}>Compare</a>
          <a href={links.github}>GitHub <ArrowUpRight aria-hidden="true" size={15} /></a>
        </nav>
      </div>
    </header>
  )
}

export function SiteFooter() {
  return (
    <footer className="site-footer">
      <div className="container footer-content">
        <div className="footer-brand">
          <a className="brand" href="/">
            <img src="/dort.svg" width="26" height="26" alt="" />
            Dort
          </a>
          <p>Open source under the MIT License.</p>
        </div>
        <nav className="nav-links" aria-label="Footer navigation">
          <a href={links.github}>GitHub</a>
          <a href={links.releases}>Releases</a>
          <a href={links.compare}>Compare</a>
        </nav>
      </div>
    </footer>
  )
}
