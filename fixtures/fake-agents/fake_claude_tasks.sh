#!/bin/sh
# Stand-in for a long-running `claude -p --input-format stream-json` process
# that reports background tasks like the real CLI (`background_tasks_changed`
# carries the full list). A message containing "start-bg" starts a quiet
# 1-second background task; any other message just gets a reply.
while IFS= read -r line; do
  case "$line" in
    *start-bg*'"type":"user"'*)
      printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
      printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"t1","task_type":"local_bash"}]}'
      printf '%s\n' '{"type":"result","is_error":false,"result":"started"}'
      (
        sleep 1
        printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
      ) &
      ;;
    *'"type":"user"'*)
      printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
      printf '%s\n' '{"type":"result","is_error":false,"result":"ok"}'
      ;;
  esac
done
wait
