#!/bin/sh
# Stand-in for `claude -p` that replies, then stays alive and silent while a
# background agent finishes, like Claude Code does. Ignores its arguments.
printf '%s\n' '{"type":"result","is_error":false,"result":"started a background agent"}'
sleep 2
