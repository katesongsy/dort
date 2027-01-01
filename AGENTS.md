# Working on Dort

- Be concise in all UI text, documentation and code comments. Short, direct sentences. State what something is or does. Avoid defensive phrasing and unnecessary contrasts such as “this doesn't do X” or “this isn't Y.” Mention limitations, expectations or rationale only when needed for correct use or an informed decision.
- Prefer straightforward defaults, clear actions and short explanations. Keep routine workflows simple while preserving necessary safeguards.
- Never require users to edit `dort.toml` by hand. Every supported configuration change must have a TUI flow that validates the change before saving. Treat manifest examples as reference, not required steps.
- Avoid internal jargon in everything users see: UI text, errors, CLI output, reports and `docs/user`.
- When an action stops, name the item and say what Dort found before giving instructions. Use the exact name of an available action. Test that common blockers explain their distinct causes on the screen or command where users meet them.
- Keep internal documents minimal, concise and high-level. Do not restate implemented behavior from the code. Keep details only when they are not evident in the code and need human attention.
- Write `docs/user` for end users, not developers: user-friendly language, no internal implementation details.
- Put design and implementation contracts in ignored `specs/` only. They are obsolete once implemented; do not maintain them as documentation.

## Releases

- Follow [the release runbook](docs/releases.md). An approved version release covers GitHub Releases, Homebrew, and crates.io unless the request limits the channels.

## TUI design

- Use `design-system/index.html` and `design-system/reference/` for new designs. They define the target standard; migrate existing screens separately.
- Regenerate captures when the reference changes. Run `python3 design-system/check.py` before review.

## Code principles

* Architecture: Separate business logic from UI, persistence and external systems. Prefer high cohesion, low coupling and consistent dependency direction.
* Readability: Use descriptive names, focused functions, explicit error handling and simple control flow.
* Maintainability: Reuse existing patterns, avoid premature abstraction and keep changes localized.
* Verification: Run formatting, linting, type checks and tests. Review the final diff for design problems.
