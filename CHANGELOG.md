# Changelog

## Unreleased (0.3.0)

### Added
* **Button labels**: icon buttons show a short name beside the icon. On by default, also for existing installs; turn it
  off in Settings > Appearance > Buttons or with `perusal-cli config set button_labels false`. A toolbar with too little
  room drops names, least important first.
* `perusal-cli` is a full command line for people and agents: reviews (local branches and GitHub/GitLab requests),
  files, batches, viewed marks, diff, search, draft comments, host threads, submit, CI and watch, AI, accounts,
  filters and presets, settings, desktop hand-off and maintenance. `--json`, exit codes, `commands --json`.
* `perusal-cli skill` and `guide` for agents, `--wizard` for people, and `perusal-cli mcp` (MCP server).
* The per-file stats of a review are cached, so repeated commands on a very large review are fast.

### Fixed
* A merged pull or merge request no longer opens as a review with no files.
* File sizes are filled in, so files over 1 MB are marked noisy and `size` filters work.
* A token whose scopes header is empty (GitHub App user tokens) is no longer rejected.

### Deprecated
* The first CLI's forms `files <repo> <branch>`, `view`, `draft`, `export`, `mr <URL>`, `gen` and `bench` are hidden
  aliases that print the new form. **They will be removed in 0.4.0.** Use `files`, `viewed mark`, `comment add`,
  `comment export`, `mr show`, `dev gen` and `dev bench`.
