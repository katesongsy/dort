# Secrets

Use Secrets for files that contain information you intentionally want to keep private while synchronizing a configuration. Dort encrypts repository copies using age X25519 keys. The deployed file in your home directory is readable by you and the application that needs it.

You do not need an external age program for Dort to create and deploy secrets. You may need one to recover an encrypted backup manually.

## Understand the three parts

- The private identity on your machine decrypts files. Keep it out of Git and back it up securely.
- The repository's public recipients file lists keys that can decrypt newly encrypted files.
- The secret's `.age` file contains encrypted contents. The home target is a separate readable local file.

Only commit the public recipients and ciphertext along with the declaration. Never commit plaintext credentials.

## Add a secret

Select **Files → Secrets → Add secret**. Enter a unique ID such as `credentials` and a home-relative destination such as `~/.config/my-app/credentials`. Review and save the declaration.

```sh
dort secrets add credentials '~/.config/my-app/credentials'
```

The ID must begin with a letter or number and may contain letters, numbers, dots, dashes and underscores. The encrypted source is `secrets/credentials.age`. A secret target must stay under HOME, outside repositories and Dort config/state, and cannot overlap other managed paths.

The declaration records the name and destination only; it does not encrypt or deploy content.

## Set up keys

In **Files → Secrets** (`6`), open **Keys** (`i`) → **Set up key** (`n`), review and confirm. Choose **Add this key** to add the current computer's public key to the repository recipients.

The CLI alternatives are:

```sh
dort secrets init
dort secrets recipients add
```

Keys shows the path of the private identity and the public recipients file. Share only the public key beginning with `age1`, never the private identity.

## Save the first encrypted copy

Select the declared secret. If the local target already exists, choose **Import existing file** to save an encrypted copy without changing the original or its permissions. If there is no local file, choose **Create new secret**, enter the content in a trusted editor and close it. Closing a new empty file saves nothing.

```sh
dort secrets import credentials
```

Review the operation. Dort hides file contents from the review. Import creates the repository copy only.

For editors, configure a trusted terminal editor through VISUAL or EDITOR. Disable swap, history, backups and sync; avoid terminal recording. Dort uses a private temporary edit file and removes it when the editor closes.

## Edit or deploy an encrypted copy

Choose **Edit encrypted copy** to change the repository's encrypted version. Saving without changing its content leaves the existing ciphertext unchanged.

Choose **Review deploy** to write a separate private local copy. Create the destination's parent folder first; it must be safely owned and writable. Dort refuses unsafe path components, symlinks, hard links and special files. The deployed file uses mode `0600`.

```sh
dort secrets edit credentials
dort secrets deploy credentials
```

Review and approve each step. An ordinary file Apply, environment run or pin activation does not deploy secrets.

To share your encrypted configuration, review and commit `dort.toml`, `secrets/recipients.txt` and the encrypted `.age` files with Git.

## Use a secret on another machine

A new computer's private key cannot decrypt ciphertext created for another recipient automatically.

1. Attach the trusted repository on the new computer and use Keys → Set up key. Copy its public `age1…` key.
2. On the original trusted computer, open Keys → Add public key and add the new public key, or run:

   ```sh
   dort secrets recipients add PUBLIC_KEY
   ```

3. Ensure the original trusted computer has a private key that can decrypt the secret. Adding a public key alone changes the recipient list, not existing ciphertext or backups.
4. When you legitimately update the secret using Edit encrypted copy, Dort encrypts the changed content for the current recipient list. **An unchanged edit is not a re-encryption operation.** If the content must stay exactly the same, either recover it with a matching existing private identity following your secure key-management process, or perform a separately verified re-encryption outside Dort with an age tool. Do not delete or modify a valid secret just to trigger an edit.
5. Commit and push the recipient list and the updated ciphertext when applicable. On the new computer, obtain that commit with Git, then choose Review deploy and verify it succeeds.

The old ciphertext and backups may still be readable only by their original recipients. Revoking access or rotating credentials requires a separate security decision; deleting a secret or changing recipient files does not rewrite Git history.

## Delete a secret

Select the secret, choose **Review deletion** and inspect the effects. **Delete secret** removes its manifest entry and encrypted repository copy and creates an encrypted backup. The local deployed file remains. Earlier Git commits retain their contents.

## Save a recovery copy

Back up your private identity in a secure, access-controlled location. Keys shows its path. Anyone with that identity can decrypt files saved for it. If you restore an identity, keep the file at mode `0600` and its private configuration folder at `0700`.

Without a matching key there is no way to recover ciphertext through Dort.

Dort preserves encrypted backups before replacing encrypted or local versions. Look under `${XDG_STATE_HOME:-$HOME/.local/state}/dort/secret-backups/` or use the saved-copy path in the operation receipt. Repository backups keep their encryption recipients; local-file backups use the host's key.

Use an age tool and matching identity to recover an encrypted backup to a new private filename, not over the live target. Inspect the recovered file privately before restoring it. Keep local backups, decrypted files and private identities out of Git and command history.

See [recovery guidance](recovery.md) and [secret CLI commands](commands.md#secrets).
