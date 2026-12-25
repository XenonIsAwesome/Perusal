# Changelog

## Unreleased (0.3.0)

### Added
* `perusal-cli` is a full command line for people and agents: reviews (local branches and GitHub/GitLab requests),
  files, batches, viewed marks, diff, search, draft comments, host threads, submit, CI and watch, AI, accounts,
  filters and presets, settings, desktop hand-off and maintenance. `--json`, exit codes, `commands --json`.
* `perusal-cli skill` and `guide` for agents, `--wizard` for people, and `perusal-cli mcp` (MCP server).
* The per-file stats of a review are cached, so repeated commands on a very large review are fast.

### Deprecated
* The first CLI's forms `files <repo> <branch>`, `view`, `draft`, `export`, `mr <URL>`, `gen` and `bench` are hidden
  aliases that print the new form. **They will be removed in 0.4.0.** Use `files`, `viewed mark`, `comment add`,
  `comment export`, `mr show`, `dev gen` and `dev bench`.
