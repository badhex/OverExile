# Contributing to OverExile

Fork the repository and create your topic branch from an active development branch. Before opening the pull request, choose that same `dev/…` branch in GitHub’s **base** dropdown. The excluded branches in the **Maintainer-only branches** ruleset are the branches open to contributors. A versioned branch closes to contributions when its release tag is created. [Current branch list](https://github.com/badhex/OverExile/rules/29442501) · [Repository branches](https://github.com/badhex/OverExile/branches)

Keep your branch up to date with its base. GitHub requires the Linux, Windows, and macOS **Rust and bridge checks** and a maintainer’s approval before merging. The checks run the Rust and JavaScript unit suites, plus the release and native helper tests on Linux. A maintainer may need to approve the first workflow run from your fork. [Local test commands](docs/development.md#tests)

GitHub allows any branch to be selected when opening a PR. OverExile closes outside PRs aimed at `main`, a retired release, or another branch outside the active list. It checks open PRs when CI is requested or completed and every 15 minutes, including PRs awaiting permission to run CI. If a PR is closed for its target, open one against an active development branch.

## Opening the next development branch

Create the development branch with the project’s CI workflow. In **Settings → Rules → Rulesets → Maintainer-only branches**, update the exclusions to list each open `refs/heads/dev/…` branch by its exact name. Remove branches as they retire. The **Development pull request tests** ruleset applies to development branches automatically. Run **Community PR targets** from Actions to apply an updated list to open PRs immediately. [Repository rulesets](https://github.com/badhex/OverExile/settings/rules)
