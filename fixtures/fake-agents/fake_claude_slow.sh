#!/bin/sh
# Stand-in for a long-running `claude -p --input-format stream-json` process
# that starts a reply to each message and never finishes it until it gets an
# `interrupt` control request, so tests can stop it. Ignores its arguments.
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"interrupt"'*)
      printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true,"result":"interrupted"}'
      ;;
    *'"type":"user"'*)
      printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
      printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Working"}}}'
      ;;
  esac
done
