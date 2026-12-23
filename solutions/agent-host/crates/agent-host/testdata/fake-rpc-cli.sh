#!/bin/sh
set -eu

thread=""
resumed=new
turns=0

if [ -n "${FAKE_CLI_LOG:-}" ]; then
  printf 'spawn %s\n' "$*" >> "$FAKE_CLI_LOG"
fi

watch_url=""
watch_token_env=""
watch_tools=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --tool-server) case "$2" in watches=*) watch_url="${2#watches=}" ;; esac; shift 2 ;;
    --tool-server-token-env) case "$2" in watches=*) watch_token_env="${2#watches=}" ;; esac; shift 2 ;;
    --tool-server-tools) case "$2" in watches=*) watch_tools="${2#watches=}" ;; esac; shift 2 ;;
    *) shift ;;
  esac
done

request_watch_run() {
  watch_token=""
  if [ -n "$watch_token_env" ]; then
    eval "watch_token=\${$watch_token_env:-}"
  fi
  {
    printf 'url=%s\n' "$watch_url"
    printf 'token=%s\n' "$watch_token"
    printf 'tools=%s\n' "$watch_tools"
    case "$line" in
      *"watch_run tool with id"*) printf 'note=yes\n' ;;
    esac
  } > "$FAKE_TOOL_CALLS.partial" && mv "$FAKE_TOOL_CALLS.partial" "$FAKE_TOOL_CALLS"
  printf '{"method":"item/started","params":{"item":{"id":"w1","type":"mcpToolCall","server":"watches","tool":"watch_run"}}}\n'
  printf '{"method":"item/completed","params":{"item":{"id":"w1","type":"mcpToolCall","server":"watches","tool":"watch_run","status":"completed"}}}\n'
}

log() {
  if [ -n "${FAKE_CLI_LOG:-}" ]; then
    printf '%s\n' "$1" >> "$FAKE_CLI_LOG"
  fi
}

request_id() {
  printf '%s' "$1" | sed -n 's/^{"id":\([0-9][0-9]*\).*/\1/p'
}

complete() {
  printf '{"method":"item/agentMessage/delta","params":{"delta":"%s: "}}\n' "$1"
  printf '{"method":"item/agentMessage/delta","params":{"delta":"%s"}}\n' "$2"
  printf '{"method":"item/completed","params":{"item":{"type":"agentMessage","text":"%s: %s"}}}\n' "$1" "$2"
  printf '{"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"inputTokens":4,"outputTokens":2}}}}\n'
  printf '{"method":"turn/completed","params":{"turn":{"id":"turn-%s","status":"completed"}}}\n' "$turns"
}

while IFS= read -r line; do
  id="$(request_id "$line")"
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"id":%s,"result":{}}\n' "$id"
      ;;
    *'"method":"initialized"'*)
      ;;
    *'"method":"thread/start"'*)
      log "$line"
      thread="thread-$$"
      printf '{"id":%s,"result":{"thread":{"id":"%s"}}}\n' "$id" "$thread"
      ;;
    *'"method":"thread/resume"'*)
      log "$line"
      thread="$(printf '%s' "$line" | sed -n 's/.*"threadId":"\([^"]*\)".*/\1/p')"
      resumed=resumed
      printf '{"id":%s,"result":{"thread":{"id":"%s"}}}\n' "$id" "$thread"
      ;;
    *'"method":"thread/inject_items"'*)
      log "$line"
      if [ -n "${FAKE_REFUSE_INJECT:-}" ]; then
        printf '{"id":%s,"error":{"code":-32601,"message":"unknown method"}}\n' "$id"
      else
        printf '{"id":%s,"result":{}}\n' "$id"
      fi
      ;;
    *'"method":"thread/compact/start"'*)
      log "$line"
      printf '{"id":%s,"result":{}}\n' "$id"
      printf '{"method":"thread/compacted","params":{"threadId":"%s","turnId":"compact-1"}}\n' "$thread"
      ;;
    *'"method":"model/list"'*)
      printf '{"id":%s,"result":{"data":[{"id":"fast-model","displayName":"Fast"},{"id":"deep-model","displayName":"Deep"},{"id":"hidden-model","hidden":true}],"nextCursor":null}}\n' "$id"
      ;;
    *'"method":"account/rateLimits/read"'*)
      printf '{"id":%s,"result":{"rateLimits":{"primary":{"usedPercent":12,"windowDurationMins":300},"secondary":{"usedPercent":40,"windowDurationMins":10080}}}}\n' "$id"
      ;;
    *'"method":"turn/interrupt"'*)
      log "$line"
      printf '{"id":%s,"result":{}}\n' "$id"
      printf '{"method":"turn/completed","params":{"turn":{"id":"turn-%s","status":"interrupted"}}}\n' "$turns"
      resumed=resumed
      ;;
    *'"method":"turn/start"'*)
      log "$line"
      turns=$((turns + 1))
      case "$line" in
        *late*) sleep 0.4 ;;
      esac
      printf '{"id":%s,"result":{"turn":{"id":"turn-%s"}}}\n' "$id" "$turns"
      case "$line" in
        *hold* | *late*)
          ;;
        *approval*)
          printf '{"id":"srv-1","method":"item/commandExecution/requestApproval","params":{"command":"ls"}}\n'
          IFS= read -r answer
          case "$answer" in
            *decline*) complete "$resumed" "declined" ;;
            *) complete "$resumed" "accepted" ;;
          esac
          resumed=resumed
          ;;
        *use-watch-run*)
          request_watch_run
          complete "$resumed" "started"
          resumed=resumed
          ;;
        *digest-report*)
          case "$line" in
            *slow*)
              n=0
              while [ "$n" -lt 300 ]; do
                printf '{"method":"item/agentMessage/delta","params":{"delta":"chunk of text "}}\n'
                n=$((n + 1))
                [ $((n % 30)) -eq 0 ] && sleep 0.1
              done
              ;;
          esac
          printf '{"method":"item/completed","params":{"item":{"type":"agentMessage","text":"{\\"items\\":[{\\"key\\":\\"day-1\\",\\"title\\":\\"IT digest\\",\\"summary\\":\\"- Release (Source)\\"}]}"}}}\n'
          printf '{"method":"turn/completed","params":{"turn":{"id":"turn-%s","status":"completed"}}}\n' "$turns"
          resumed=resumed
          ;;
        *crash*)
          echo "fake agent crashed" >&2
          exit 3
          ;;
        *failing*)
          printf '{"method":"turn/completed","params":{"turn":{"id":"turn-%s","status":"failed","error":{"message":"usage limit reached"}}}}\n' "$turns"
          resumed=resumed
          ;;
        *)
          complete "$resumed" "ok"
          resumed=resumed
          ;;
      esac
      ;;
  esac
done
