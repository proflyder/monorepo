#!/bin/sh
set -eu

all_args="$*"
session=""
resumed=new
stream_input=0
tool_config=""
allowed=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --new-session) session="$2"; shift 2 ;;
    --resume-session) session="$2"; resumed=resumed; shift 2 ;;
    --stream-input) stream_input=1; shift ;;
    --tool-config) tool_config="$2"; shift 2 ;;
    --allow) allowed="$2"; shift 2 ;;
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
    *use-watch-run*)
      {
        printf 'config=%s\n' "$tool_config"
        printf 'token=%s\n' "${AGENT_HOST_WATCHES_MCP_TOKEN:-}"
        printf 'tools=%s\n' "$allowed"
        case "$prompt" in
          *"watch_run tool with id"*) printf 'note=yes\n' ;;
        esac
      } > "$FAKE_TOOL_CALLS.partial" && mv "$FAKE_TOOL_CALLS.partial" "$FAKE_TOOL_CALLS"
      printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"w1","name":"mcp__watches__watch_run"}]}}\n'
      printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w1","is_error":false}]}}\n'
      ;;
    *digest-report*)
      case "$prompt" in
        *slow*)
          n=0
          while [ "$n" -lt 300 ]; do
            delta "chunk of text "
            n=$((n + 1))
            [ $((n % 30)) -eq 0 ] && sleep 0.1
          done
          ;;
      esac
      printf '{"type":"result","subtype":"success","is_error":false,"result":"{\\"items\\":[{\\"key\\":\\"day-1\\",\\"title\\":\\"IT digest\\",\\"summary\\":\\"- Release (Source)\\"}]}","session_id":"%s"}\n' "$session"
      resumed=resumed
      return 0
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
  case "$prompt" in
    *steps*)
      printf '{"type":"assistant","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":30000},"content":[{"type":"tool_use","id":"t1","name":"mcp__home__state"}]}}\n'
      printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":false}]}}\n'
      printf '{"type":"assistant","message":{"usage":{"input_tokens":20,"cache_read_input_tokens":31000},"content":[{"type":"text","text":"done"}]}}\n'
      printf '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"%s","usage":{"input_tokens":30,"output_tokens":5,"cache_read_input_tokens":61000}}\n' "$session"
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
