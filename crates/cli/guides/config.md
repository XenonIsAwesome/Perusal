# guide: config

Settings, keymap, themes, hidden buttons, notifications.

These commands edit the same files the desktop app uses. The app reads them when it starts, so **restart it to see a change**.
Change settings with the app closed: a running app writes its own copy of the settings back the next time you change something in it.

## Settings

    perusal-cli config list
    perusal-cli config list --section ai --json
    perusal-cli config list --changed
    perusal-cli config get agent
    perusal-cli config set agent codex
    perusal-cli config set hide_whitespace true
    perusal-cli config unset agent
    perusal-cli config reset --yes

The sections are `review`, `ai`, `hosts`, `notifications` and `interface`. Every setting has a type, a default and, where it applies,
the list of allowed values (`choices` in JSON). A value of the wrong type, outside its range or not in the list exits 2 and nothing
is saved. Lists and objects take JSON (`hidden_controls` also takes `a,b,c`); `commits_height` takes a number or `none`.
`--dry-run` shows what would change. `config reset` asks first (without a terminal it needs `--yes`) and keeps the hosts you sign in
to, their OAuth client ids and the finished first-run setup; tokens, reviews, presets and keymap.toml are other files and stay.
It does remove custom grouping rules.

A settings file that does not load is never overwritten: every command that would change it is refused (exit 2) until you fix or delete the file, and commands that only use it warn `settings_unreadable` and go on with the defaults.

## Window-only keys

`config list` marks them `gui_only`. They can be read and set, but change nothing in a terminal: panel widths and open state,
fonts, line height, ligatures, theme settings, title bar, diff layout, markdown mode, pane layout, hidden buttons, notifications,
AI on/off, button labels
(`button_labels`, on by default) and similar. The keys that do change what the CLI does are `group_related`, `group_rules`, `hide_whitespace`,
`files_tree`, `agent`, `agent_path`, `agent_command`, `model`, `effort`, `agent_timeout_mins`, `hosts` and `oauth_client_ids`.

## Keys

    perusal-cli keys list
    perusal-cli keys set comment z
    perusal-cli keys set quick_open Ctrl+Shift+o
    perusal-cli keys reset comment
    perusal-cli keys reset

A key is one character (`n` and `N` differ, in the app too), `F1` to `F24`, or a name such as `Enter`, `Space`, `Backspace` or
`PageDown` (names are not case sensitive), with `Ctrl+`, `Alt+` or (with one of those) `Shift+`. Keys the app uses itself
(`escape`, `F5`, and with `Ctrl` `f`, `q`, `w`, `Tab` and the zoom keys, whatever else is held) and keys another action has are
refused; rebind that action first. Only your changes are written to keymap.toml, and its comments and unknown keys stay (a
comment on an override that is removed goes with it). `keys reset` with no action removes every override; the file is deleted
when nothing else is in it.

## Themes

    perusal-cli theme list
    perusal-cli theme path
    perusal-cli theme docs
    perusal-cli theme check my-theme.toml
    perusal-cli theme use github-dark

Built-in themes are `dark`, `light`, `github-dark` and `github-light`. A custom theme is a `.toml` file in the themes folder,
named after the file. `theme docs` writes (if missing) and prints the AGENTS.md there, which describes the format: make the file,
run `theme check` until it says `ok` (it exits 2 and lists every problem), then `theme use`. With `follow_os` on, the app uses
`theme_light` and `theme_dark` instead of `theme`.

## Hidden buttons

    perusal-cli controls list
    perusal-cli controls list --ai
    perusal-cli controls hide sort presets
    perusal-cli controls show sort
    perusal-cli controls reset

These are the buttons of the review screen. Settings and Home cannot be hidden. While `ai_enabled` is false the AI buttons are
hidden too.

## Notifications

    perusal-cli notify list
    perusal-cli notify set ci_failed off
    perusal-cli notify set all off
    perusal-cli notify test

`all` is the master switch. The desktop app and `watch` send the notifications (see `guide ci`); `notify test` sends one (Linux needs
`notify-send`).

## Where things are

    perusal-cli config path

It prints the settings file (`~/.config/perusal/settings.toml`), keymap.toml, the themes and prompts folders, the data folder and
the database. The files under `~/.config/perusal` follow `XDG_CONFIG_HOME`; `--home` and `PERUSAL_HOME` move only the data folder.

## Next

mcp  ·  basics
