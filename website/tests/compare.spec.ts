import { expect, test } from "@playwright/test"

test("links to the comparison from the homepage and the guide", async ({ page }) => {
  await page.goto("/")
  const navigation = page.getByRole("navigation", { name: "Main navigation" })
  await expect(page.getByRole("main").getByRole("link", { name: /Compare Dort with chezmoi/ })).toHaveAttribute("href", "/compare/")
  await navigation.getByRole("link", { name: "Compare", exact: true }).click()
  await expect(page).toHaveURL("/compare/")
  await expect(navigation.getByRole("link", { name: "Compare" })).toHaveAttribute("aria-current", "page")
  await page.goto("/docs/")
  await navigation.getByRole("link", { name: "Compare", exact: true }).click()
  await expect(page).toHaveURL("/compare/")
})

test.describe("static comparison", () => {
  test.use({ javaScriptEnabled: false })

  test("serves searchable article content, sources, metadata and next steps without JavaScript", async ({ page, request }, info) => {
    await page.setViewportSize({ width: 1440, height: 1000 })
    const response = await page.goto("/compare/")
    expect(response?.status()).toBe(200)
    await expect(page).toHaveTitle("Dort vs chezmoi, yadm, GNU Stow and mise | Dort")
    await expect(page.locator("link[rel=canonical]")).toHaveAttribute("href", "https://dort.sh/compare/")
    await expect(page.locator('meta[property="og:type"]')).toHaveAttribute("content", "article")
    await expect(page.locator('meta[name="description"]')).toHaveAttribute("content", /Compare five approaches/)
    const article = page.getByRole("article")
    await expect(article.getByRole("heading", { level: 1 })).toHaveCount(1)
    await expect(article.getByRole("rowheader")).toHaveText(["Dort", "chezmoi", "yadm", "GNU Stow", "mise"])
    for (const competitor of ["chezmoi", "yadm", "GNU Stow", "mise"]) {
      await expect(article.getByRole("heading", { name: `Dort vs ${competitor}`, exact: true })).toBeVisible()
    }
    for (const source of ["https://www.chezmoi.io/", "https://yadm.io/", "https://www.gnu.org/", "https://mise.jdx.dev/"]) {
      expect(await article.locator(`a[href^="${source}"]`).count()).toBeGreaterThan(0)
    }
    await expect(article.getByText(/On-change scripts run during an approved environment apply/)).toBeVisible()
    await expect(page.locator("script")).toHaveCount(0)

    const localLinks = await article.locator('a[href^="/"]').evaluateAll((elements) =>
      [...new Set(elements.map((element) => (element as HTMLAnchorElement).pathname))],
    )
    for (const path of localLinks) {
      expect((await request.get(path)).status(), path).toBe(200)
    }
    expect((await request.get("/scripts/compare.tsx")).status()).toBe(404)
    await page.screenshot({ path: info.outputPath("compare-desktop.png"), fullPage: true })
    await page.keyboard.press("Tab")
    await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused()
    await page.keyboard.press("Enter")
    await expect(page.getByRole("main")).toBeFocused()
    await article.getByRole("link", { name: "Try Dort" }).click()
    await expect(page).toHaveURL("/docs/getting-started/")
  })

  test("keeps comparison and navigation readable on a narrow screen", async ({ page }, info) => {
    await page.setViewportSize({ width: 320, height: 680 })
    await page.goto("/compare/")
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320)
    await expect(page.getByRole("navigation", { name: "Main navigation" }).getByRole("link", { name: "Compare" })).toBeInViewport()
    const table = page.getByRole("table")
    expect((await table.boundingBox())?.width).toBeLessThanOrEqual(288)
    await expect(table.getByRole("rowheader")).toHaveCount(5)
    const capture = page.getByRole("img", { name: /terminal interface showing managed/ })
    await capture.scrollIntoViewIfNeeded()
    await expect(capture).toHaveJSProperty("currentSrc", new URL("/tui-files-compact.svg", page.url()).href)
    await page.screenshot({ path: info.outputPath("compare-mobile.png"), fullPage: true })
    await page.getByRole("link", { name: "Manage your first file" }).click()
    await expect(page).toHaveURL("/docs/first-dotfile/")
  })
})
