#!/bin/zsh
# 由 LaunchAgent 每小时调用；是否真正签到由 collector --scheduled 判断。
set -u
setopt NULL_GLOB 2>/dev/null || true
RES="${0:A:h}"
# 用确定的跳过条件避免空启 Node。字段不合法时仍交给 collector 处理。
cfg="${AGENT_QUOTA_CONFIG:-$HOME/.config/agent-quota/config.json}"
if [[ -r "$cfg" ]] && zmodload zsh/datetime; then
  strftime -s today '%Y-%m-%d'
  strftime -s hour '%H'
  scheduled=$(/usr/bin/plutil -extract checkin.hour raw -expect integer -o - "$cfg" 2>/dev/null)
  exec_due=0
  # A separate opt-in can be due even if the other two services have finished.
  if [[ "$(/usr/bin/plutil -extract checkin.doubao.enabled raw -expect bool -o - "$cfg" 2>/dev/null)" == true ]]; then
    start=$(/usr/bin/plutil -extract checkin.doubao.start raw -expect string -o - "$cfg" 2>/dev/null)
    last=$(/usr/bin/plutil -extract checkin.doubao.date raw -expect string -o - "$cfg" 2>/dev/null)
    bj=$(TZ=Asia/Shanghai /bin/date +%F:%H)
    day=${bj%:*}
    if [[ -n "$start" && "$start" < "$day" || "$start" == "$day" ]]; then
      if [[ "$last" < "$day" && "${scheduled:-9}" == <0-23> ]] && (( 10#${bj##*:} >= 10#${scheduled:-9} )); then
        exec_due=1
      fi
    fi
  fi
  if [[ "$exec_due" != 1 ]]; then
    if [[ "$(/usr/bin/plutil -extract checkin.auto raw -expect bool -o - "$cfg" 2>/dev/null)" == false ]]; then
      exit 0
    fi
    if [[ "$(/usr/bin/plutil -extract checkin.lastDate raw -expect string -o - "$cfg" 2>/dev/null)" == "$today" ]]; then
      exit 0
    fi
    if [[ "$scheduled" == <0-23> ]] && (( 10#$hour < scheduled )); then
      exit 0
    fi
  fi
fi
NODE="$(command -v node 2>/dev/null || true)"
if [ -z "$NODE" ]; then
  for candidate in \
    "$HOME/.nvm/current/bin/node" \
    "$HOME"/.nvm/versions/node/*/bin/node \
    "$HOME/.volta/bin/node" \
    "$HOME/.asdf/shims/node" \
    "$HOME/.local/bin/node" \
    /opt/local/bin/node /opt/homebrew/bin/node /usr/local/bin/node /usr/bin/node; do
    if [ -x "$candidate" ]; then NODE="$candidate"; break; fi
  done
fi
if [ -z "$NODE" ]; then
  echo "checkin: node not found (nvm/fnm/asdf/volta/homebrew). See README troubleshooting." >&2
  exit 1
fi
exec "$NODE" "$RES/collector.js" --checkin --scheduled --write-config
