# Profiles, clone and environment

## Sub-features

- Save a profile choice and reopen Dort to check that it stays selected.
- Clone and register into a new folder without applying its files or tools.
- Review one ordered environment plan. Check and resume an uncertain install without repeating it.
- Abandon an unfinished environment run without changing completed work.
- Repair the invalid manifest of an unregistered clone without changing its registration.

## How to get to it (user POV)

In **Overview → Profiles**, select a profile and choose **Local choice**. Pick **Use defaults**, **On**, or **Off**, then approve **Save profile choice**. Check that disabling it leaves any existing link or package in place.

In **Overview**, choose **Clone repository**. Press `Tab` to enter a **Git source** and **New folder**. Approve **Clone and register**. Confirm clone leaves home destinations untouched. A kept invalid clone can offer **Repair manifest** and then **Review attach**.

Open **Overview → Environment** (`3`). Check that the plan distinguishes item headings, statuses, and blockers. If the plan needs tool results, use **Check environment** (`c`). Review the commands, choose **Run checks**, and verify Dort shows the results for this session and returns to the plan without installing anything or applying links. Approve **Run environment** separately and read the result, and press Esc. In **Files → Managed**, press `F5` to refresh data and history. Verify the link on disk and **Linked** in the refreshed list. After a stopped run, open **Environment run** in **Recovery**. Scroll to the end of each review before approving.

## Driving it with the harness

Run the CLI and TUI cases with an isolated test directory for each process:

```sh
python3 scripts/test.py full
```

The CLI cases are `saved_profile_off_keeps_installed_link_and_temporary_flag_wins_once`, `clone_review_and_invalid_manifest_keep_home_targets_untouched`, `environment_plan_stops_on_uncertain_result_and_resumes_without_repeating_installs`, and `environment_process_interruption_leaves_durable_intent_and_never_replays`. The TUI cases are `saved_profiles_requires_review_then_reopens_from_local_configuration`, `clone_form_review_registers_without_creating_home_link`, and `environment_review_and_resume_check_tools_before_touching_editor`. They use the production input and approval handlers, a real local Git source, and a disposable Homebrew fixture. The environment cases read the actual link and verify that each package installs once.

For TUI recovery, create a disposable run with `drive.py new`. Use the `support/environment.toml` and `support/environment-brew.sh` fixtures under `crates/dort/tests/` to stop a run after `a` is confirmed and `b` is uncertain. Change the fixture manifest while the run is unfinished. Choose **Review resume** on the stopped result or the blocked Environment plan. On the blocked Resume review, choose **Review abandon**, inspect the review, then cancel. Check that neither the run record nor provider call log changed. Open the review again and confirm. Check that the old record is archived in the repository's private `environment` directory, the completed `a` command and package remain, and no new provider command ran. Open **Overview → Environment** and verify it requires **Check environment** before retry. The CLI interruption test `environment_abandon_archives_and_requires_fresh_check_and_install_close` also proves that a fresh check alone cannot bypass an unresolved journal.

For manifest recovery, clone a local Git source whose `dort.toml` contains `schema = 1` and a legacy `ubuntu` key. Confirm clone publishes the folder but does not register it. Choose **Repair manifest** on the clone result and inspect the `ubuntu`/`linux` diff. Verify the draft opens for the clone without asking for its path. Cancel and compare the original bytes. Approve a new review, then compare the private `before.toml` to the original and verify the repaired manifest parses. Confirm the registry is unchanged until a separate attach.

To prove SSH clone, expose a trusted Unix socket as `SSH_AUTH_SOCK` and create a trusted `~/.ssh/known_hosts`, then run `cargo test -p dort-core --test clone_ssh --locked`. It covers SSH preview acceptance, refusal when `known_hosts` changes before approval, and the missing agent or host trust messages. For a full clone proof, use a disposable SSH server and loaded agent key, then confirm Home files and packages stay untouched.

## Gotchas

- **Plan** and `--dry-run` must leave the package-manager log unchanged.
- A local clone source must use an absolute path. An SSH clone needs a trusted `SSH_AUTH_SOCK` socket and a trusted `~/.ssh/known_hosts` file. Check that an invalid clone stays on disk but has no registration.
- After a failed or interrupted install, Resume must remain blocked until a fresh check confirms the package from the package manager. Use a fixture provider. Never interrupt a real package install to verify this path.
