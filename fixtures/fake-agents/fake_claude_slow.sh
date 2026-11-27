#!/bin/sh
# Stand-in for `claude -p ... --output-format stream-json` that starts a reply
# and then hangs, so tests can stop it. Ignores its arguments.
printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake"}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Working"}}}'
sleep 30
