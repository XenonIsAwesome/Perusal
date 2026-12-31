# guide: auth

Tokens, device flow, gh/glab import, private CAs, doctor.

A token is the only thing that proves who you are to GitHub or GitLab. It never goes on the command line (it would
show in `ps`, shell history and logs), in JSON output, or in the database.

## Hosts

`github.com` and `gitlab.com` are always configured. A self-hosted GitHub Enterprise or GitLab host is added once:

```
perusal-cli host list
perusal-cli host add git.example.com --kind gitlab
perusal-cli host add ghe.example.com --kind github
perusal-cli host remove git.example.com --yes
```

The list is the desktop app's list (settings.toml). Removing a host keeps its token until `auth logout`.

## Signing in

Pipe the token in. A terminal is refused so a typed token cannot show on screen.

```
printf %s "$TOKEN" | perusal-cli auth login github.com --token-stdin
perusal-cli auth token-page github.com
```

Other ways, each checked with the host before it is saved (`--no-verify` skips the check, for offline use):

```
perusal-cli auth login gitlab.com --from-cli
perusal-cli auth login github.com --device --client-id Iv1.abc123
perusal-cli auth import
perusal-cli auth import --host git.example.com
```

* `--from-cli` takes the login of `gh` (GitHub) or `glab` (GitLab). `auth import` takes all of them, including
  Enterprise and self-hosted hosts, and adds the hosts it finds.
* `--device` is the OAuth device flow: open the printed address and enter the code. It needs an OAuth app; its
  client id (not a secret) comes from `--client-id` or from settings. `PERUSAL_OAUTH_BASE` replaces `https://HOST` for it.
* With none of these flags, `PERUSAL_TOKEN` is saved if it is set.
* `PERUSAL_TOKEN` also stays a fallback: when a host has no saved token, every command uses it.

Scopes: GitHub needs `repo` (a fine-grained token: Pull requests read and write, Contents read), GitLab needs `api`.
`auth token-page HOST` prints the page that creates such a token. A token that is accepted but too narrow is not saved
(exit 4) and the message says which scope is missing. Hosts that do not report scopes (fine-grained GitHub tokens, GitLab
OAuth tokens) are accepted as they are.

## Where tokens live

Keychain first (`secret-tool`: GNOME Keyring, KWallet), else a 0600 file under `~/.config/perusal/tokens/`. Never the
database. `PERUSAL_NO_KEYRING=1` forces files. The desktop app uses the same store, so signing in here signs the app in
and the other way round. `auth logout HOST` deletes the saved token (it asks; `--yes` in scripts).

## Private CAs

A host with a certificate from a company CA needs `PERUSAL_CA_FILE=/path/ca.pem` (PEM). `doctor` checks that the file
loads and tells you when a host fails on a certificate.

## Reading status and doctor

```
perusal-cli auth status
perusal-cli auth status git.example.com --json
perusal-cli doctor
perusal-cli doctor --fix
```

`auth status` lists each host with its user, token source (`keychain`, `file`, `env`), scopes when the host reports them, and a
state: `ok`, `weak`, `rejected`, `unreachable`, `not_signed_in` (`unchecked` with `--offline`). With a HOST it exits 4 unless the
token works, so scripts can use it as a check. `doctor` checks git, the database, folders, token file permissions, the keychain,
the CA file, each host (reachable, token valid), the agent CLIs and the terminal. `--fix` creates missing folders and
tightens token file permissions, nothing else. `--strict` exits 1 when a check fails.

## Exit 4 (auth_required)

A command needed a token and there is none, the host rejected it, or it lacks a scope. The error's `hint` names the fix:
sign in with `perusal-cli auth login HOST --token-stdin`, then run the command again. An agent without access to a token
should stop and ask the user to sign in; it must never ask for the token in chat or put it in a command.

## Next

reviews  ·  basics
