#!/bin/sh
# A stand-in for claude/codex in the `ai` tests: no model is called. Each test copies it into its own folder and steers it with
# files next to it (the agent environment is minimal, so environment variables would not reach it):
#   mode      "fail", "sleep" or "nested" (run perusal-cli from inside the snapshot); anything else answers
#   answer    what it prints; answer.1, answer.2... override it for that call
# It records env, cwd, args and calls there.
d=$(dirname "$0")
if [ "$1" = "--version" ]; then echo "fake-agent 1.2.3"; exit 0; fi
n=$(($(cat "$d/calls" 2>/dev/null || echo 0) + 1))
echo "$n" > "$d/calls"
env > "$d/env"
pwd > "$d/cwd"
printf '%s\n' "$@" > "$d/args"
ls -a > "$d/files"
case "$(cat "$d/mode" 2>/dev/null)" in
  fail) echo "boom: not signed in" >&2; exit 3 ;;
  sleep)
    sleep 60 &
    echo $! > "$d/child.tmp" && mv "$d/child.tmp" "$d/child"
    wait ;;
  nested)
    "$(cat "$d/bin")" ai agents > "$d/nested.out" 2>&1
    echo $? > "$d/nested.code" ;;
esac
if [ -f "$d/answer.$n" ]; then cat "$d/answer.$n"; else cat "$d/answer"; fi
