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

## Set up this host

In **Files → Secrets**, choose **Set up key** and confirm. Then choose **Add this key** and confirm. **Recipients** shows the public key.

For the CLI, create a host key and add its public recipient:

```sh
dort --yes secrets init
dort --yes secrets recipients add
```

Add a public `age1…` recipient to let another host read future versions. In the CLI run `dort --yes secrets recipients add AGE_RECIPIENT`. In the TUI choose **Recipients → Add recipient**. Only share and paste public keys. Check the recipient list after pulling repository changes. Every listed recipient can read new saves. Adding a recipient leaves existing encrypted files and backups unchanged.

## Edit and deploy

Set `VISUAL` or `EDITOR` to a trusted terminal editor. Turn off swap files, backups, history and account sync for the editor first. Avoid terminal recording while editing. Dort opens a private temporary copy, then removes it when the editor returns. The first edit starts empty. Saving an unchanged existing secret keeps the original encrypted file.

```sh
dort secrets edit credentials
dort secrets deploy credentials
```

**Edit** saves the encrypted file. **Deploy** writes a readable local copy with mode `0600` (only you can read or write it). Create the local parent folder before deploying. Use a parent owned by you or root and not writable by group or others. Dort refuses symlinked paths and hardlinked or non-regular files.

In **Files → Secrets**, select the secret and choose **Edit** or **Deploy**, then review and confirm. The review shows paths, the action and whether Dort will save an encrypted backup. File contents stay hidden. In the terminal, confirm to save. For scripts, use `--yes` to write. Use `--dry-run` to review without writing or opening the editor.

Commit `dort.toml`, `secrets/recipients.txt` and the `.age` files. Keep the decrypted files, private keys and local backups out of Git. General file operations do not deploy declared secrets.

## Save a recovery copy

Back up `${XDG_CONFIG_HOME:-$HOME/.config}/dort/age-identity.txt` in a trusted, private location. Anyone with that key can decrypt versions saved for it. If you lose the key, restore the copy on the intended host with file permissions `0600` and keep the Dort config directory private (`0700`). Do not paste the private key into Dort or pass it on the command line. Without a matching private key, ciphertext cannot be recovered. To use a second host, you can instead add its own public key before saving future versions.

Dort saves encrypted backups before replacing either the encrypted file or the local copy. Find them under `${XDG_STATE_HOME:-$HOME/.local/state}/dort/secret-backups/` or in the write receipt. Backups of repository files keep their original recipients. Backups of local copies use this host's key. Use a matching private key and an age tool to recover a backup to a private location. Check the restored file before using it. Recovery is manual.
