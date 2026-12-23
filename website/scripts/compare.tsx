import { lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { renderToStaticMarkup } from "react-dom/server"
import { links, SiteFooter, SiteHeader } from "../src/site-chrome.tsx"

const title = "Dort vs chezmoi, yadm, GNU Stow and mise"
const description = "Compare five approaches to dotfiles and developer environments. See where Dort's interactive Git-based workflow fits, and when another tool is a better choice."
const canonical = "https://dort.sh" + links.compare
const generator = "Dort comparison generator"
const marker = `<meta name="generator" content="${generator}"/>`

function ComparisonArticle() {
  return (
    <article className="guide-article comparison-article" aria-labelledby="comparison-title">
      <p className="eyebrow">Developer environment managers / comparison</p>
      <h1 id="comparison-title">{title}</h1>
      <p className="comparison-lead">Your dotfiles are only part of your setup. What about your terminal tools, machine-specific settings, and the scripts that make a new workstation feel like yours?</p>
      <p>There are several excellent ways to manage this work. GNU Stow keeps links simple, yadm brings Git directly to your home directory, chezmoi excels at portable configuration, and mise manages tool versions and project environments. Dort takes a different approach: a review-driven terminal interface for the setup you want to keep in Git, across macOS, Linux and WSL.</p>
      <div className="comparison-callout">
        <h2>Why consider Dort?</h2>
        <p>If you enjoy a terminal UI like lazygit, but want that experience for your entire personal development environment, Dort is designed for you. Discover files, choose profiles, check tools and review changes in one place, then commit your configuration with ordinary Git.</p>
        <a className="comparison-primary" href={links.quickStart}>Try Dort <span aria-hidden="true">→</span></a>
      </div>

      <h2 id="at-a-glance">Five tools, five approaches</h2>
      <table className="comparison-table">
        <caption>Choose by workflow, rather than by feature count.</caption>
        <thead>
          <tr><th scope="col">Tool</th><th scope="col">Core approach</th><th scope="col">Best fit</th></tr>
        </thead>
        <tbody>
          <tr className="comparison-dort"><th scope="row">Dort</th><td>Git repository, declared resources, interactive review</td><td>Personal workstation setups with visibility and control</td></tr>
          <tr><th scope="row">chezmoi</th><td>Source state, templates, secrets and scripts</td><td>Advanced cross-machine configuration</td></tr>
          <tr><th scope="row">yadm</th><td>Git working tree in your home directory</td><td>Git-first users who prefer editing files in place</td></tr>
          <tr><th scope="row">GNU Stow</th><td>Symlinks from package directories</td><td>Small, transparent dotfile collections</td></tr>
          <tr><th scope="row">mise</th><td>Tool versions, environment variables, tasks and bootstrap</td><td>Project runtimes and broader machine provisioning</td></tr>
        </tbody>
      </table>

      <h2 id="dort">What makes Dort different?</h2>
      <p>Dort treats the files, tools and scripts of your personal environment as related parts of one setup. You can use its CLI or open the TUI with <code>dort</code>. The comparison covers the development version, including scripts and the latest provider settings. Check the <a href={links.releases}>release notes</a> for the features available in your installed version.</p>
      <figure className="comparison-capture terminal-figure">
        <picture className="terminal-picture">
          <source media="(max-width: 48rem)" srcSet="/tui-files-compact.svg" width="470" height="304" />
          <img src="/tui-files-wide.svg" width="806" height="304" alt="Dort's terminal interface showing managed .gitconfig, .tmux.conf and .zshrc links." loading="lazy" />
        </picture>
        <figcaption className="terminal-caption">Inspect your managed dotfiles in the terminal, using the same interface you use to make changes. <a className="terminal-full-size" href="/tui-files-compact.svg">Open full-size capture</a></figcaption>
      </figure>
      <ul>
        <li><strong>Bring your existing configuration.</strong> Discover and adopt regular files, link them from a Git checkout, and inspect the proposed changes before approving them. Generated files can use Jinja templates; sensitive files can be managed with <a href="/docs/secrets/">age encryption</a>.</li>
        <li><strong>Share what belongs on each machine.</strong> Use a base profile for common settings and additional profiles for work, personal or platform-specific setups. Turning off a profile leaves existing links and packages in place.</li>
        <li><strong>Know which tools are missing.</strong> Declare Homebrew and npm packages and <a href="/docs/commands-tools/">check actual package-manager inventory</a>. Review missing packages before installing them. Choose an existing Node runtime and npm install location on each machine, without declaring Node itself as a Dort tool.</li>
        <li><strong>Run setup scripts deliberately.</strong> Declare manual or on-change scripts, review their content and prerequisites, and inspect run history. On-change scripts run during an approved environment apply when needed, not just because you pulled a Git commit.</li>
        <li><strong>Choose when updates reach your machine.</strong> Live links follow the checkout. For selected files you want to update deliberately, <a href="/docs/sync/">pin a committed version</a>, review incoming changes and activate an approved commit. Restore an earlier retained version if needed.</li>
      </ul>
      <p>These workflows are designed to make the next change visible before you approve it. That is especially useful when taking a configuration repository to a new machine. Package installers and scripts can still change the system; review the commands and trust the code before running them.</p>

      <h2 id="chezmoi">Dort vs chezmoi</h2>
      <p><a href="https://www.chezmoi.io/what-does-chezmoi-do/">chezmoi</a> is an excellent choice for complex dotfile repositories. Its source-state model, templating, platform support and password-manager integrations make it particularly flexible. It also provides diffs, dry runs and scripts, including a documented <a href="https://www.chezmoi.io/user-guide/advanced/install-packages-declaratively/">package installation pattern</a>.</p>
      <p>Choose Dort if you prefer to configure and inspect your setup in an interactive terminal UI, with package declarations and script history visible alongside your files. Choose chezmoi if sophisticated templates, external secret sources or native Windows support matter more to you.</p>

      <h2 id="yadm">Dort vs yadm</h2>
      <p><a href="https://yadm.io/">yadm</a> suits developers who want the Git workflow they already know. It tracks files directly in the home directory and also supports machine-specific alternatives, templating, encrypted files and bootstrap scripts.</p>
      <p>Dort is a good fit when you want a separate, explicit repository and resource mappings, rather than a Git working tree across your home directory. Its file adoption, pinned versions and environment checks provide a guided workflow for managing what is installed and in use. yadm remains a great choice if editing and committing home files in place is your priority.</p>

      <h2 id="stow">Dort vs GNU Stow</h2>
      <p><a href="https://www.gnu.org/s/stow/manual/stow.pdf">GNU Stow</a> is appealing because its model is so easy to understand: arrange your files into directories, and Stow creates links into the target directory. It detects conflicts, offers a simulation mode and can adopt existing files. Git and any additional provisioning are up to you.</p>
      <p>Dort also supports live links and adds an interactive view of managed state, profiles and declared tools. If your only need is linking a few configuration directories, Stow may be all you need. If your dotfile repo has gradually grown into a workstation setup, Dort brings those related tasks together.</p>

      <h2 id="mise">Dort vs mise</h2>
      <p><a href="https://mise.jdx.dev/">mise</a> is particularly strong at selecting tool versions as you move between projects, loading their environment variables and running development tasks. It also supports <a href="https://mise.jdx.dev/bootstrap.html">machine bootstrap</a> and dotfile management, so its scope now extends beyond project runtimes.</p>
      <p>Dort focuses on your personal development environment and offers a terminal UI for reviewing and applying it. It currently uses Homebrew and npm for package declarations rather than switching language runtimes per project. You can use both: let mise manage project-specific runtimes and tasks, and Dort manage your personal settings and workstation tools. Keep ownership of each file and package clear so the tools do not work against each other.</p>

      <h2 id="get-started">Start with one file</h2>
      <p>You do not need to migrate everything at once. Try Dort with a non-sensitive regular configuration file such as <code>~/.tmux.conf</code>:</p>
      <ol>
        <li>Back up your file, then <a href="/#install">install Dort</a> and run <code>dort</code>.</li>
        <li>Create or attach a separate Git repository in Overview. In Files, discover or manually adopt the file, read the preview and approve the change.</li>
        <li>Commit the configuration with Git. Add a tool declaration in Tools, check whether it is installed, and review an install only if needed.</li>
      </ol>
      <p>If another manager already controls the file, leave it in place and start with a different one. Dort is an experimental pre-1.0 project; start small and keep backups.</p>
      <div className="comparison-callout comparison-end">
        <h2>Your development environment, everywhere.</h2>
        <p>Dort is open source under the MIT License. Explore the quick start, try the terminal UI, or inspect the source before deciding whether it fits your workflow.</p>
        <div className="comparison-actions">
          <a className="comparison-primary" href="/#install">Install Dort <span aria-hidden="true">→</span></a>
          <a href="/docs/first-dotfile/">Manage your first file</a>
          <a href={links.github}>View on GitHub</a>
        </div>
      </div>
      <p className="comparison-note">Published by the Dort project. Feature comparison reviewed December 2026 using the linked projects' documentation. This is a workflow guide, not a benchmark or an exhaustive feature matrix.</p>
    </article>
  )
}

function comparisonHtml() {
  return "<!doctype html>\n" + renderToStaticMarkup(
    <html lang="en">
      <head>
        <meta charSet="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <meta name="theme-color" content="#f6f4ed" />
        <meta name="generator" content={generator} />
        <title>{title + " | Dort"}</title>
        <meta name="description" content={description} />
        <link rel="canonical" href={canonical} />
        <link rel="icon" href="/dort.svg" type="image/svg+xml" />
        <link rel="stylesheet" href="/src/site.css" />
        <meta property="og:type" content="article" />
        <meta property="og:url" content={canonical} />
        <meta property="og:title" content={title} />
        <meta property="og:description" content={description} />
      </head>
      <body>
        <a className="skip-link" href="#main">Skip to content</a>
        <SiteHeader currentPage="compare" />
        <main id="main" className="container comparison-layout" tabIndex={-1}>
          <ComparisonArticle />
        </main>
        <SiteFooter />
      </body>
    </html>,
  ) + "\n"
}

export function generateComparison(siteDir: string) {
  const dir = join(siteDir, "compare")
  if (!lstatSync(dir, { throwIfNoEntry: false })) mkdirSync(dir)
  if (!lstatSync(dir).isDirectory()) throw new Error(`Not a generated comparison directory: ${dir}`)
  const entry = join(dir, "index.html")
  const stat = lstatSync(entry, { throwIfNoEntry: false })
  if (stat && !stat.isFile()) throw new Error(`Not a generated comparison file: ${entry}`)
  const previous = stat ? readFileSync(entry, "utf8") : ""
  if (stat && !previous.includes(marker)) throw new Error(`Refusing to overwrite ${entry}`)
  const html = comparisonHtml()
  if (previous !== html) writeFileSync(entry, html)
  return entry
}
