import { ArrowDown, ArrowRight, Check, FileCode, GitBranch, Minus } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Install } from "./install"
import { links, SiteFooter, SiteHeader } from "./site-chrome"

function TerminalCapture() {
  return (
    <figure className="terminal-figure">
      <div className="frame-label eyebrow" aria-hidden="true">
        <span>Fig. 01</span><span>Files / Managed</span>
      </div>
      <picture className="terminal-picture">
        <source media="(max-width: 48rem)" srcSet="/tui-files-compact.svg" width="470" height="304" />
        <img
          src="/tui-files-wide.svg"
          width="806"
          height="304"
          alt="Dort's Files view lists .gitconfig, .tmux.conf, and .zshrc as linked."
        />
      </picture>
      <figcaption className="terminal-caption">
        Dort's Files view, showing managed dotfiles.
        <a className="terminal-full-size" href="/tui-files-compact.svg">Open full-size capture</a>
      </figcaption>
    </figure>
  )
}

function Workflow() {
  return (
    <section className="workflow" aria-labelledby="workflow-heading">
      <p className="eyebrow">The workflow</p>
      <h2 id="workflow-heading">What you can do in Dort</h2>
      <div className="workflow-grid">
        <article>
          <p className="step-label eyebrow"><span>01</span> Files</p>
          <div className="step-diagram tree-diagram" aria-hidden="true">
            <div className="tree-root"><GitBranch size={15} /> dotfiles/</div>
            <div className="tree-entries"><span><FileCode size={14} /> dort.toml</span><span>files/</span></div>
          </div>
          <h3>Keep dotfiles in Git</h3>
          <p>In Files, adopt existing dotfiles and link them into your home directory. Review each change before you apply it.</p>
        </article>
        <article>
          <p className="step-label eyebrow"><span>02</span> Profiles</p>
          <div className="step-diagram profile-diagram" aria-hidden="true">
            <span className="profile-chip profile-base">base</span>
            <div className="profile-branches">
              <span className="profile-chip">work</span>
              <span className="profile-chip">personal</span>
            </div>
          </div>
          <h3>Share a base setup</h3>
          <p>Keep shared files and tools in the base profile. Open Profiles to select the setup this machine needs.</p>
        </article>
        <article>
          <p className="step-label eyebrow"><span>03</span> Tools</p>
          <div className="step-diagram tools-diagram" aria-hidden="true">
            <div><span>ripgrep</span><span className="tool-state"><Check size={14} /> Installed</span></div>
            <div><span>prettier</span><span className="tool-state tool-missing"><Minus size={14} /> Missing</span></div>
          </div>
          <h3>Check the tools you expect</h3>
          <p>In Tools, check whether declared Homebrew and npm packages are installed. Review what is missing before you install it.</p>
        </article>
      </div>
      <p className="comparison-teaser">Already using another dotfile or environment manager? <a href={links.compare}>Compare Dort with chezmoi, yadm, GNU Stow and mise <ArrowRight size={16} aria-hidden="true" /></a></p>
    </section>
  )
}

export function App() {
  return (
    <>
      <a className="skip-link" href="#main">Skip to content</a>
      <SiteHeader />
      <main id="main" className="container" tabIndex={-1}>
        <section className="hero" aria-labelledby="hero-heading">
          <div className="hero-copy">
            <h1 id="hero-heading">Your dotfiles,<br /> <span>in the terminal.</span></h1>
            <p className="hero-lead">Manage dotfiles, profiles, and tools in Dort's terminal UI. Keep your setup in Git.</p>
            <div className="hero-actions">
              <Button asChild size="lg" className="hero-button">
                <a href="#install">Install Dort <ArrowDown aria-hidden="true" /></a>
              </Button>
              <Button asChild size="lg" variant="outline" className="hero-button">
                <a href={links.quickStart}>Quick start <ArrowRight aria-hidden="true" /></a>
              </Button>
            </div>
            <p className="hero-launch">Run <code>dort</code> after installing. <a href="/docs/commands/#interactive-interface">Interactive interface</a></p>
          </div>
          <TerminalCapture />
        </section>
        <Install releasesUrl={links.releases} />
        <Workflow />
      </main>
      <SiteFooter />
    </>
  )
}
