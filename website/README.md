# Dort website

Cloudflare Workers Static Assets serves the `dort.sh` homepage, user guide and comparison article.

## Work locally

Use Node.js 22.13+ on the 22.x line, or Node.js 24+, with pnpm 10.34.5. Run these commands from `website/`:

```sh
pnpm install --frozen-lockfile
pnpm run dev
```

`pnpm run build` writes the static site to `dist/`. Keep optional dependencies enabled so pnpm installs the prebuilt esbuild and workerd binaries without running their install scripts.

Edit the guide in `../docs/user/`. Vite generates the guide HTML before dev and build. `README.md` maps to `/docs/`; other files map to `/docs/<filename>/` without the `.md` extension. Use relative Markdown links between guide pages. A missing page or heading fails the build. Restart the dev server after editing Markdown.

Edit the comparison article in `scripts/compare.tsx`. Vite generates static HTML at `/compare/`. Keep competitor claims grounded in their current official documentation.

The Button, Badge, and Tabs source comes from the shadcn/ui New York registry.

## Verify

Run `pnpm run verify` to lint, typecheck, build, and check the Cloudflare configuration without deploying. Run the browser tests against a local Cloudflare preview:

```sh
pnpm exec playwright install --only-shell chromium
pnpm test
```

The tests check guide navigation with JavaScript disabled, keyboard navigation, clipboard copy, and the mobile fallback. Screenshots and failure traces stay in `test-results/`. For manual testing, run `pnpm run preview` and open `http://127.0.0.1:8787/`.

## Refresh the terminal capture

The homepage SVGs came from Dort 0.6.0 running in a pseudo-terminal with a disposable HOME and isolated XDG directories. The capture used `scripts/test-terminal.py` in the repo root to drive Dort and `pyte` to render the terminal cells.

1. Initialize a repository named `dotfiles` in a disposable HOME. Create and adopt sample `.gitconfig`, `.tmux.conf`, and `.zshrc` files, then confirm they are links.
2. Run `dort` and press `f` to open **Files / Managed**. Verify all three rows say **Linked**.
3. Capture the screen at 96 columns by 19 rows and 56 columns by 19 rows. Export each terminal screen as SVG. Replace `public/tui-files-wide.svg` and `public/tui-files-compact.svg`, then run the browser tests.

## Deploy to dort.sh

Deploy only when authorized to publish to `dort.sh`. The domain must be an active zone in the target Cloudflare account. The authorized deploy attaches the custom domain and Cloudflare manages its DNS record and certificate.

```sh
pnpm exec wrangler login
pnpm run verify
pnpm run deploy
```
