# guide: ai

Ask, review, generate; agents, models, safety.

**Agents: only run `ai` commands when the user asked.** They start another agent on the user's account.

## What runs

Your own claude, gemini, codex or opencode CLI, read-only where the agent has such a mode, in a copy of the code at the
pinned head (a snapshot folder, without `.git`). The agent's environment holds no tokens. Nothing is ever posted: the most
an `ai` command writes is a chat message, a draft, a saved view or a grouping rule.

## Which agent

    perusal-cli ai agents                    # installed or not, version, the configured one
    perusal-cli ai models                    # models and effort levels of the configured agent
    perusal-cli ai models codex

The agent, model and effort come from the settings. `--agent`, `--model` and `--effort` change one call. Naming another
agent does not carry the configured model or effort over to it.

## Ask

    perusal-cli ai ask 'Is it safe to hold this guard across the await?' --path src/lock.rs --lines 20-34
    echo 'What does this change?' | perusal-cli ai ask - --commit 9f3c2a1
    perusal-cli ai ask 'Could this overflow?' --path src/a.rs --lines 44 --as-draft

`--old` takes the line numbers from the old side. `--as-draft` saves the answer as an AI draft on the selection (a general
draft without `--path`). The conversation is the review's chat, the same one the desktop app shows:

    perusal-cli ai chat show
    perusal-cli ai chat new

## Review

    perusal-cli ai review
    perusal-cli ai review --path 'src/**/*.rs' --filter '!noisy' --min-severity major
    perusal-cli ai review --replace --dedupe

Findings become drafts tagged AI with a severity (blocker, major, minor, nit), each inline, on a whole file or
global. `--replace` removes the earlier AI drafts
(with `--path` or `--filter`, only those on the reviewed files). Your own drafts are never touched. Read them with
`comment list --ai`, then edit, delete or `submit` them yourself.

The prompt holds up to 60000 characters of patch. Above that the command warns: review a large request in parts.

## Generate

    perusal-cli ai generate filter 'big unviewed Rust files' --apply
    perusal-cli ai generate sort 'largest changes first'
    perusal-cli ai generate rule 'group Go files with their tests' --apply

The answer is checked with the real parser before you see it, and asked for once more when it is invalid. `--apply` saves a
filter or sort as the review's view, or adds the rule to the grouping rules.

## Watching and stopping

`--stream` prints activity and partial answers as they arrive; `--jsonl` prints them as one event per line, then the result.
`--prompt-only` prints what would be sent and runs nothing. `--dry-run` runs the agent but saves nothing.
`--timeout 30` (minutes, or `90s`) replaces the setting; `0` is no limit. Ctrl+C ends the agent and saves nothing.

## Prompt templates

    perusal-cli ai prompts list
    perusal-cli ai prompts show review
    perusal-cli ai prompts set chat --file my-chat.md
    perusal-cli ai prompts reset chat

A template is Markdown with `{{placeholders}}`; `list` names the ones each template fills.

## When it fails

Exit 8: the agent is missing (`agent_missing`), or it failed, timed out, was stopped or answered with something unusable
(`agent_failed`). Run the agent once by hand to check that it is signed in. `ai` commands also exit 8 when run from inside an
agent's snapshot, so an agent Perusal started cannot start another.

## Next

config  ·  basics
