#!/bin/sh
# Stand-in for `claude -p` that tracks saved sessions like the real CLI:
# `--session-id` for a saved id fails with "already in use", and `--resume`
# for an unknown id fails with "No conversation found". A new session is saved
# and then answered with an error result (like running out of usage credits).
mode=""
id=""
while [ $# -gt 0 ]; do
  case "$1" in
    --session-id) mode=new; id="$2"; shift ;;
    --resume) mode=resume; id="$2"; shift ;;
  esac
  shift
done
saved="$FAKE_CLAUDE_STATE/$id"
if [ "$mode" = new ]; then
  if [ -f "$saved" ]; then
    echo "Error: Session ID $id is already in use." >&2
    exit 1
  fi
  : > "$saved"
  printf '%s\n' '{"type":"result","is_error":true,"result":"Out of usage credits."}'
  exit 1
fi
if [ ! -f "$saved" ]; then
  echo "No conversation found with session ID: $id" >&2
  exit 1
fi
printf '%s\n' '{"type":"result","is_error":false,"result":"resumed ok"}'
