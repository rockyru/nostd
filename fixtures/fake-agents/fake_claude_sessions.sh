#!/bin/sh
# Stand-in for a long-running `claude -p --input-format stream-json` process
# that tracks saved sessions like the real CLI: `--session-id` for a saved id
# fails with "already in use", and `--resume` for an unknown id fails with
# "No conversation found". The first message of a new session is saved and
# answered with an error result (like running out of usage credits); later
# messages get a normal reply.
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
if [ "$mode" = new ] && [ -f "$saved" ]; then
  echo "Error: Session ID $id is already in use." >&2
  exit 1
fi
if [ "$mode" = resume ] && [ ! -f "$saved" ]; then
  echo "No conversation found with session ID: $id" >&2
  exit 1
fi
first=1
while IFS= read -r line; do
  case "$line" in
    *'"type":"user"'*)
      if [ "$mode" = new ] && [ "$first" = 1 ]; then
        : > "$saved"
        printf '%s\n' '{"type":"result","is_error":true,"result":"Out of usage credits."}'
      else
        printf '%s\n' '{"type":"result","is_error":false,"result":"resumed ok"}'
      fi
      first=0
      ;;
  esac
done
