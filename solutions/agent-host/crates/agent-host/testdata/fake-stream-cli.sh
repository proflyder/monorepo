#!/bin/sh
set -eu

all_args="$*"
session=""
resumed=new
stream_input=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --new-session) session="$2"; shift 2 ;;
    --resume-session) session="$2"; resumed=resumed; shift 2 ;;
    --stream-input) stream_input=1; shift ;;
    --interactive-login)
      printf 'Visit https://login.example.invalid/authorize?code=true\nPaste code here if prompted > '
      IFS= read -r code
      [ -n "$code" ] || exit 1
      mkdir -p "$AGENT_CONFIG_DIR"
      printf '{"code":"%s"}\n' "$code" > "$AGENT_CONFIG_DIR/credentials.json"
      printf 'Login successful.\n'
      exit 0
      ;;
    *) shift ;;
  esac
done

if [ -n "${FAKE_CLI_LOG:-}" ]; then
  printf 'spawn %s\n' "$all_args" >> "$FAKE_CLI_LOG"
fi

delta() {
  printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"%s"}}}\n' "$1"
}

emit_turn() {
  prompt="$1"
  case "$prompt" in
    *crash*) echo "fake agent crashed" >&2; exit 3 ;;
    *expired*) echo "Invalid API key, please run login" >&2; exit 1 ;;
  esac
  printf '{"type":"system","subtype":"init","session_id":"%s"}\n' "$session"
  case "$prompt" in
    *hold*) sleep 30 ;;
  esac
  case "$prompt" in
    *tool*)
      printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__home__state"}]}}\n'
      printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":false}]}}\n'
      ;;
  esac
  case "$prompt" in
    /compact*)
      printf '{"type":"result","subtype":"success","is_error":false,"result":"","session_id":"%s"}\n' "$session"
      resumed=resumed
      return 0
      ;;
    /usage*)
      printf '{"type":"result","subtype":"success","is_error":false,"result":"Current session: 43%% used","session_id":"%s"}\n' "$session"
      resumed=resumed
      return 0
      ;;
  esac
  case "$prompt" in
    *ratelimit*)
      printf '{"type":"result","subtype":"success","is_error":true,"result":"usage limit reached","session_id":"%s"}\n' "$session"
      resumed=resumed
      return 0
      ;;
  esac
  denials='[]'
  case "$prompt" in
    *forbidden*) denials='[{"tool_name":"shell"}]' ;;
  esac
  delta "$resumed: "
  delta "ok"
  printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s: ok"}]}}\n' "$resumed"
  printf '{"type":"result","subtype":"success","is_error":false,"result":"%s: ok","session_id":"%s","duration_ms":5,"usage":{"input_tokens":4,"output_tokens":2},"permission_denials":%s}\n' "$resumed" "$session" "$denials"
  resumed=resumed
}

if [ "$stream_input" -eq 1 ]; then
  while IFS= read -r line; do
    emit_turn "$line"
  done
else
  emit_turn "$(cat)"
fi
