# Choose a file mode

Dort can manage an ordinary source file as a link, render a template into a regular file, or deploy a private file from encrypted content. A live link can also be pinned to a particular approved Git version.

Choose the mode based on how the application reads and changes its configuration.

| Type | Repository contains | Home path contains | When updates appear |
| --- | --- | --- | --- |
| Live link | Ordinary source file | Symlink to checkout | Immediately when the source changes |
| Pinned link | Ordinary source file and Git history | Symlink to a retained approved copy | After you approve another version |
| Generated | Jinja template and declared inputs | Regular rendered file | After you review deployment/update |
| Encrypted secret | Age ciphertext and public recipients | Private regular file | After you review secret deployment |

A pin is a local state of a link, rather than a distinct manifest file mode. An encrypted secret is a separate manifest resource. Regular generated and secret files are not symlinks.

## Live link: everyday dotfiles

Choose this for files you want to edit directly and keep in Git. A typical example is `~/.tmux.conf`.

When you edit the repository source, the application sees the new contents through the link. Editing the file at its home path can also change the repository source. Some applications replace the link with a new regular file instead; Dort reports the mismatch when it checks the mapping.

[Manage dotfiles](manage-dotfiles.md)

## Pinned link: controlled updates

A pinned link reads a retained, read-only copy of one approved commit. Editing the checkout or pulling an upstream commit leaves the pinned copy unchanged. Incoming fetch and activation are separate reviewed actions.

Use a live link instead if an application must edit its configuration source.

[Update pinned files from Git](sync.md)

## Generated file: different values per host

Use a template when the contents depend on non-secret machine details. For example, share a base Git configuration but render a different email address on each machine.

Dort shows the proposed output before deployment. Changes to a template do not immediately change a previously generated file. If an app or person changed the deployed file, review replacement rather than overwriting it as an ordinary update.

[Generate configuration files](commands-generated.md)

## Encrypted file: private contents

Use Secrets for credentials or other sensitive files that you intentionally want to store encrypted in Git. The ciphertext is shared with recipients; the private decryption key and deployed readable file stay local.

Adding a new recipient alone does not grant access to existing ciphertext. See the multi-machine instructions in [Secrets](secrets.md).

## How to deploy

Ordinary links can be applied directly or together with tools through Environment. Templates, secrets and pin activation have their own deployment reviews. Each mode has different recovery boundaries; see [Review, apply and recovery](reviews.md).
