# guide: filter

One expression language filters and sorts the changed files. The desktop app's filter and sort rows use the same one, and presets
saved here show in its presets menu. Put expressions in single quotes, so the shell leaves `!`, `&&` and `"` alone.

## Check before you use

    perusal-cli filter check 'additions > 50 && !viewed'
    perusal-cli filter check 'changed desc, path asc' --sort
    perusal-cli filter test 'name ~ /test/' --sort 'changed desc' --limit 10
    perusal-cli filter suggest 'viewed && ad'

A mistake exits 2 and points at it. With `--json`, `error.item` is `{code, column, length, message, suggestions}`; `column` counts
characters from 1, and an error at the end points one past it. `filter test` runs on the current review and prints how many files
match, with a sample.

## Use one

    perusal-cli files --filter '!noisy && !generated && additions > 20' --sort 'changed desc'
    perusal-cli review view --filter '!noisy' --sort 'changed desc'
    perusal-cli viewed mark --filter 'whitespace'

## Fields

`perusal-cli filter fields` prints this table from the program you are running.

<!-- fields: generated from the code; UPDATE_GOLDEN=1 cargo test -p perusal-cli --test filter_cmds -->
| Field | Type | Description |
| --- | --- | --- |
| `name` | string | file name |
| `path` | string | full path |
| `extension` | string | extension without the dot |
| `ext` | string | extension without the dot |
| `language` | string | detected language |
| `status` | string | added, modified, deleted, renamed |
| `binary` | boolean | binary file |
| `generated` | boolean | generated or vendored file |
| `additions` | number | lines added |
| `deletions` | number | lines removed |
| `net` | number | additions minus deletions |
| `ratio` | number | balance of adds and removes, 0 to 0.5 |
| `hunks` | number | number of hunks |
| `size` | number | file size in bytes |
| `viewed` | boolean | marked as viewed |
| `comments` | number | number of comments |
| `unresolved` | number | unresolved threads |
| `ai` | boolean | flagged by AI |
| `noisy` | boolean | collapsed by default (lockfiles, generated, huge) |
| `added` | number | lines added |
| `removed` | number | lines removed |
| `changed` | number | additions plus deletions |
| `whitespace` | boolean | only whitespace changed |
| `meaningful` | number | lines changed ignoring whitespace |
| `content` | string | text of the added and removed lines: content ~ "todo" or content ~ /(?i)unwrap\(/ |
<!-- /fields -->

## Operators

    && || !                 and, or, not
    == != < > <= >=         compare (`=` is the same as `==`)
    + - * / %               arithmetic
    x ~ /regex/             x matches the regular expression (`(?i)` ignores case)
    x ~ "text"              x contains the text (no pattern characters, case matters)

Booleans such as `viewed` or `noisy` stand on their own. Strings go in double quotes.

```filter
additions > 50 && !viewed
status == "added" || status == "renamed"
language == "rust" && path ~ /^crates\//
name ~ "_test"
!noisy && (comments > 0 || unresolved > 0)
ratio > 0.25 && meaningful < changed
```

## content

`content` is the text of the added and removed lines. It is read from git the first time an expression uses it, which takes much
longer on a large request than filtering on the other fields, so narrow with those first.

```filter
content ~ "TODO"
language == "rust" && content ~ /(?i)unwrap\(/
```

## Aggregates

`avg`, `sum`, `max`, `min` and `count` take one expression and are computed over every file of the review, whatever else the
filter says. `top(n, expr)` and `bottom(n, expr)` are true for the n files with the largest or smallest value; files that tie
with the n-th are included. `perusal-cli filter functions` lists them.

```filter
changed > avg(changed)
additions == max(additions)
sum(additions) > 1000 && additions > 100
count(viewed) == 0
top(5, changed) && !noisy
bottom(3, size)
```

## Sort

Comma separated tiers, each an expression followed by `asc` (the default) or `desc`. A later tier breaks ties of the earlier ones.

```sort
changed desc
language, additions - deletions desc, path asc
top(10, changed) desc, name asc
```

## Presets

A preset is a filter and a sort under a name, either global or for one project (the origin remote, else the repository path).

    perusal-cli preset save backend --filter 'path ~ /^crates/ && !noisy' --sort 'changed desc' --project
    perusal-cli preset save unread --filter '!viewed'
    perusal-cli preset default backend --project
    perusal-cli preset list
    perusal-cli preset show backend
    perusal-cli preset resolve
    perusal-cli preset apply backend
    perusal-cli files --preset default
    perusal-cli preset default --clear --project
    perusal-cli preset delete unread --yes

`default` means the project's default preset, else the global one; `preset resolve` says which that is. The desktop app applies it
when a review opens, unless the review already has a saved view. `apply` sets the saved view of the current review. Without
`--project`, `save`, `delete` and `default` change the global presets. `delete` asks first and needs `--yes` without a terminal.

## Grouping rules

Files that belong together (a source file and its test) are reviewed as one batch. A rule is a regular expression with a named
group `stem`; files matching the same rule with the same stem go together, across folders.

    perusal-cli rules list
    perusal-cli rules test '^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$'
    perusal-cli rules add go-tests --label 'Go with tests' --pattern '^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$'

## Next

diff  ·  files  ·  basics
