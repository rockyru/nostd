#!/bin/sh
# Stand-in for a long-running `claude -p --input-format stream-json` process
# that answers each message right away, then reports back a second later in a
# turn it starts by itself, like a background agent finishing. Control
# requests are echoed to stderr so tests can check them.
while IFS= read -r line; do
  case "$line" in
    *'"type":"control_request"'*)
      echo "$line" >&2
      ;;
    *'"type":"user"'*)
      printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
      printf '%s\n' '{"type":"assistant","message":{"id":"m-reply","content":[{"type":"text","text":"Started a background agent."}]}}'
      printf '%s\n' '{"type":"result","is_error":false,"result":"started a background agent"}'
      (
        sleep 1
        printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
        printf '%s\n' '{"type":"assistant","message":{"id":"m-bg","content":[{"type":"text","text":"Background agent finished."}]}}'
        printf '%s\n' '{"type":"result","is_error":false,"result":"background done"}'
      ) &
      ;;
  esac
done
wait
