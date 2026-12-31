# guide: admin

Doctor, caches, database, completions, GUI hand-off.

## The desktop app

The app and the command line share one database, so a review and its drafts are the same in both. A running app does
not see changes made here until it is told:

```
perusal-cli gui open
perusal-cli gui open github.com/o/r#3
perusal-cli gui open ~/src/app:feature
perusal-cli gui refresh
perusal-cli gui register --dry-run
```

* `gui open [TARGET]` shows the review in the app: the running one, or a newly started one. With no target it is the
  current review. `--dry-run` says which of the two it would do.
* `gui refresh` makes a running app re-read the database (drafts, viewed marks, groups, saved filter and sort, chat).
  With no app running it does nothing and succeeds. It does not move a review to a new head. The app reads its own
  database: changes made with another `--db` or `--home` are not seen.
* `gui register` makes this user's desktop open `perusal://` links with the app (Linux only).

The app is the `perusal` program next to `perusal-cli` or on `PATH`; `PERUSAL_GUI=/path/to/perusal` overrides that.

## Disk space

```
perusal-cli cache list
perusal-cli cache path
perusal-cli cache prune --dry-run
perusal-cli cache prune --older-than 30d --yes
```

`cache/` holds partial clones, one per project; `snapshots/` holds the read-only code copies agents work in.
`cache prune` removes only what no saved review uses, so discard a finished review first. Both can be rebuilt. It asks
first; without a terminal it exits 7 unless `--yes` is given.

## The database

```
perusal-cli db path
perusal-cli db stats --json
perusal-cli db vacuum --dry-run
perusal-cli db vacuum --yes
```

`db vacuum` rewrites the file to free space. It refuses (exit 2) while the desktop app is running or another process
holds a lock.

## Shell completions

```
perusal-cli completions bash
perusal-cli completions zsh
perusal-cli completions fish
```

Source the printed script from your shell's startup file, for example
`echo 'source <(perusal-cli completions bash)' >> ~/.bashrc` (`powershell` and `elvish` work too). Saved reviews are
offered where a TARGET is expected, and changed files where a PATH is.

## Checking the setup

    perusal-cli doctor
    perusal-cli doctor --json
    perusal-cli doctor --fix
    perusal-cli doctor --strict

`doctor` checks git, the database, folders, tokens, hosts, agent CLIs and the terminal, and says how to fix each problem.
`--fix` repairs what is safe (creates missing folders, sets token files to mode 0600). `--strict` exits 1 when a check fails,
for scripts. See `perusal-cli guide auth` for the sign-in checks.

## Version and the command schema

    perusal-cli version
    perusal-cli commands --json

`version` prints the version, the git commit and the JSON schema number. `commands --json` lists every command with its
arguments, options and exit codes and marks the ones that post to a host or are for people only; it is generated from the
binary, so it cannot be out of date.

## Test data and performance

    perusal-cli dev gen /tmp/big-mr --files 200 --lines 2000
    perusal-cli dev bench --files 10000 --lines 500000

`dev gen` writes a repository with a `main` and a `feature` branch. `dev bench` generates one in the temporary folder and checks
the budgets, exiting 1 when one is missed: open under 1 s, opening it again (the file index is cached per review and head)
under 200 ms, filter and sort under 100 ms, memory under 1 GB and a 50,000-line file ready under 1.5 s. Use a release build;
a debug build misses them.

## Next

files  ·  basics
