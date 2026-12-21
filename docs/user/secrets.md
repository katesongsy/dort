# Secrets

Use Secrets to keep a private file encrypted in your Dort repository and deploy a readable copy on this machine. Dort uses age X25519 keys. You do not need to install age to use Dort.

## Add a secret

1. Select your repository and open **Files → Secrets → Add secret**.
2. Enter a unique ID, such as `credentials`, and a local file path, such as `~/.config/my-app/credentials`.
3. Choose **Review changes**, then **Save name and path**.

For the CLI, quote the path and confirm the review:

```sh
dort secrets add credentials '~/.config/my-app/credentials'
```

Start the ID with a letter or number. Use letters, numbers, dots, dashes, or underscores. The ID sets the encrypted filename, such as `secrets/credentials.age`. Choose a path under your home folder, outside Git repositories and Dort config and state. It cannot overlap another managed path. Dort saves an absolute path under Home as `~/…`.

## Set up keys

Your private key unlocks files and stays on this computer. The repository's public keys determine which computers can unlock new saves.

In **Files → Secrets** (`6`), choose **Keys** (`k`), then **Set up key** (`k`) and confirm. Choose **Add this key** (`a`) so this computer can unlock new saves. **Keys** shows public keys and the paths to your private key and the repository's public keys file.

In the CLI, set up your private key and add its public key:

```sh
dort --yes secrets init
dort --yes secrets recipients add
```

To let another computer read new saves, choose **Keys → Add public key** or run `dort --yes secrets recipients add PUBLIC_KEY`. Share and paste only public `age1…` keys. Adding a public key leaves older encrypted files and backups unchanged.

## Save the first encrypted copy

Select your secret in **Files → Secrets**. The action depends on what Dort finds:

- **Import existing file** saves an encrypted copy of your local file without opening an editor. The local file and its permissions stay unchanged.
- **Create new secret** opens your editor when there is no local file. Enter content, save and exit. Closing the empty file saves nothing.

Press Enter to start, then review and confirm the save. Import saves only the encrypted copy. To import in the CLI, run `dort secrets import ID`.

## Edit or deploy an encrypted copy

Select a saved secret and choose **Edit encrypted copy** (e) or **Review deploy** (Enter). Deploy is separate from saving the encrypted copy.

For editing or creating a new secret, set `VISUAL` or `EDITOR` to a trusted terminal editor. Turn off swap, backups, history and account sync. Avoid terminal recording. Dort edits a private temporary file and removes it when the editor closes. Saving without changes keeps the existing encrypted file.

```sh
dort secrets edit credentials
dort secrets deploy credentials
```

Deploy writes a readable local copy with mode `0600` (only you can read or write it). Create the local parent folder before deploying. Use a parent owned by you or root and not writable by group or others. Dort refuses symlinked paths and hardlinked or non-regular files.

Reviews show the affected paths and any encrypted backup. File contents stay hidden. In the CLI, confirm at the prompt or use `--yes` in scripts. `--dry-run` previews without writing or opening the editor.

Commit `dort.toml`, `secrets/recipients.txt` and the `.age` files. Keep the decrypted files, private keys and local backups out of Git. General file operations do not deploy declared secrets.

## Delete a secret

Select a secret and choose **Review deletion** (`d`). Confirm **Delete secret** to remove its entry and encrypted repository copy. Dort saves an encrypted backup and leaves the local file unchanged. Deletion leaves earlier Git commits unchanged.

## Save a recovery copy

Find your private key path in **Keys** and back up that file in a private location. Anyone with that key can decrypt versions saved for it. If you lose the key, restore the copy on the intended host with file permissions `0600` and keep the Dort config directory private (`0700`). Do not paste the private key into Dort or pass it on the command line. Without a matching private key, ciphertext cannot be recovered. To use a second host, you can instead add its own public key before saving future versions.

Dort saves encrypted backups before replacing either the encrypted file or the local copy. Find them under `${XDG_STATE_HOME:-$HOME/.local/state}/dort/secret-backups/` or in the write receipt. Backups of repository files keep their original recipients. Backups of local copies use this host's key. Use a matching private key and an age tool to recover a backup to a private location. Check the restored file before using it. Recovery is manual.
