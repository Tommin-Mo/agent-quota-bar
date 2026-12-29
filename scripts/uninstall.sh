#!/bin/bash
set -euo pipefail

export LC_ALL=C
TARGET="/Applications/AgentQuotaBar.app"
SUPPORT="$HOME/.config/agent-quota"
WIDGET_DIR="$HOME/Library/Application Support/AgentQuotaBar"
WIDGET="$WIDGET_DIR/widget-values.json"
LABELS=("com.agentquota.checkin" "com.agentquota.usage")

REMOVE_APP=0
PURGE=0
DRY_RUN=0

usage() {
  cat <<'EOF'
用法: scripts/uninstall.sh [选项]

  （无选项）   注销并删除 com.agentquota.checkin / com.agentquota.usage 两个 LaunchAgent，保留 App 与配置
  --app        同时删除已验证的 /Applications/AgentQuotaBar.app（请先退出应用）
  --purge      同时删除 ~/.config/agent-quota 和本机小组件余额快照，保留独立备份
  --all        --app + --purge
  --dry-run    只打印将执行的动作，不修改任何东西
  -h, --help   显示本帮助

请先在自动化页关闭“登录时启动”并退出应用，等后台任务完成后再卸载。
EOF
}

for arg in "$@"; do
  case "$arg" in
    --app) REMOVE_APP=1 ;;
    --purge) PURGE=1 ;;
    --all) REMOVE_APP=1; PURGE=1 ;;
    --dry-run) DRY_RUN=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

info() {
  echo "==> $*"
}

run() {
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '    would run:'
    printf ' %q' "$@"
    printf '\n'
  else
    "$@"
  fi
}

fail() { echo "卸载已停止，$*" >&2; exit 1; }
plist_value() { /usr/bin/plutil -extract "$2" raw -o - "$1" 2>/dev/null; }
identity() { /usr/bin/stat -f '%d:%i:%m:%z' "$1" || fail '无法确认文件身份'; }
DOMAIN="gui/$(/usr/bin/id -u)"
AGENTS="$HOME/Library/LaunchAgents"
EXE="$TARGET/Contents/MacOS/AgentQuotaBar"
SHIM="$TARGET/Contents/Resources/checkin-background.sh"

check_idle() {
  local app="${TARGET//./[.]}" status=0
  /usr/bin/pgrep -f "^$app/Contents/MacOS/AgentQuotaBar( |$)|(^| )$app/Contents/Resources/((ClientCompatibility/)?collector[.]js|checkin-background[.]sh)( |$)" >/dev/null || status=$?
  case "$status" in
    1) ;;
    0) fail '请先退出应用并等待后台任务结束' ;;
    *) fail '无法核实应用及后台任务状态' ;;
  esac
}

check_app() {
  local contents="$TARGET/Contents" info="$TARGET/Contents/Info.plist"
  [ "$REMOVE_APP" = 1 ] || return 0
  [ ! -L "$TARGET" ] || fail '安装目录是符号链接'
  [ -e "$TARGET" ] || return 0
  [ -d "$TARGET" ] && [ ! -L "$contents" ] && [ ! -L "$contents/MacOS" ] &&
    [ -f "$EXE" ] && [ -x "$EXE" ] && [ ! -L "$EXE" ] && [ -f "$info" ] && [ ! -L "$info" ] &&
    [ "$(plist_value "$info" CFBundleIdentifier)" = com.tommin.agentquotabar ] &&
    [ "$(plist_value "$info" CFBundleExecutable)" = AgentQuotaBar ] &&
    [ "$(plist_value "$info" CFBundlePackageType)" = APPL ] &&
    [ "$(plist_value "$info" AQBRuntime)" = rust ] &&
    [ "$(plist_value "$info" AQBBuildFlavor)" = production ] &&
    /usr/bin/codesign --verify --strict --deep "$TARGET" || fail '无法确认安装包是本程序的正式版'
  identity "$TARGET"
}

check_data() {
  [ "$PURGE" = 1 ] || return 0
  [ ! -L "$HOME/.config" ] && [ ! -L "$SUPPORT" ] || fail '数据目录是符号链接'
  [ -e "$SUPPORT" ] || return 0
  [ -d "$SUPPORT" ] && [ -O "$SUPPORT" ] && [ -f "$SUPPORT/config.json" ] &&
    [ -O "$SUPPORT/config.json" ] && [ ! -L "$SUPPORT/config.json" ] || fail '无法确认数据目录属于当前用户的 Agent 额度'
  local marker
  for marker in "$SUPPORT"/{config.json.flock,last-snapshot.json,history.json,local-usage.json,usage.json}; do
    if [ -f "$marker" ] && [ -O "$marker" ] && [ ! -L "$marker" ]; then
      identity "$SUPPORT"
      return
    fi
  done
  fail '未能确认应用数据，保留目录'
}

check_widget() {
  [ "$PURGE" = 1 ] || return 0
  [ ! -L "$HOME/Library" ] && [ ! -L "$HOME/Library/Application Support" ] &&
    [ ! -L "$WIDGET_DIR" ] && [ ! -L "$WIDGET" ] || fail '小组件路径是符号链接'
  [ -e "$WIDGET" ] || return 0
  [ -O "$WIDGET_DIR" ] && [ -O "$WIDGET" ] && [ -f "$WIDGET" ] &&
    /usr/bin/plutil -extract providers raw -expect array -o - "$WIDGET" >/dev/null 2>&1 ||
    fail '无法确认小组件快照，已保留文件'
  identity "$WIDGET"
}

# Verify both the on-disk plist and the job launchd actually loaded.
job_state() {
  local label="$1" file="$AGENTS/$1.plist" exe='' arg='' id='' report
  [ ! -L "$HOME/Library" ] && [ ! -L "$AGENTS" ] && [ ! -L "$file" ] || fail '启动任务路径是符号链接'
  if [ -e "$file" ]; then
    [ -f "$file" ] && [ -O "$file" ] && [ "$(plist_value "$file" Label)" = "$label" ] || fail '启动任务身份不符'
    exe="$(plist_value "$file" ProgramArguments.0)" || fail '缺少任务程序'
    arg="$(plist_value "$file" ProgramArguments.1)" || fail '缺少任务参数'
    [ "$(/usr/bin/plutil -extract ProgramArguments raw -expect array -o - "$file" 2>/dev/null)" = 2 ] ||
      fail '启动任务参数格式不符'
    if plist_value "$file" Program >/dev/null; then
      [ "$(plist_value "$file" Program)" = "$exe" ] || fail '启动程序与参数不一致'
    fi
    if [ "$label" = com.agentquota.checkin ]; then
      { [ "$exe" = "$EXE" ] && [ "$arg" = --checkin-background ]; } ||
        { [ "$exe" = /bin/zsh ] && [ "$arg" = "$SHIM" ]; } || fail '同名签到任务指向其他程序'
    else
      [ "$exe" = "$EXE" ] && [ "$arg" = --usage-sample ] || fail '同名采集任务指向其他程序'
    fi
    id="$(identity "$file")" || exit 1
  fi
  if report="$(/bin/launchctl print "$DOMAIN/$label" 2>&1)"; then
    [ -n "$id" ] && /usr/bin/awk -v file="$file" -v exe="$exe" -v arg="$arg" '
      { sub(/^[[:space:]]+/, "") }
      $0 == "path = " file { path++ }
      $0 == "program = " exe { program++ }
      $0 == "state = not running" { idle++ }
      $0 == "arguments = {" { start = NR }
      start && NR == start+1 && $0 == exe { first++ }
      start && NR == start+2 && $0 == arg { second++ }
      start && NR == start+3 && $0 == "}" { end++ }
      END { exit !(path==1 && program==1 && idle==1 && first==1 && second==1 && end==1) }
    ' <<< "$report" || fail '已加载任务与文件不符或尚在运行'
    printf 'loaded:%s' "$id"
  else
    [ "$?" = 113 ] && [[ "$report" == *"Could not find service"* ]] || fail '无法核实后台任务状态'
    printf '%s' "$id"
  fi
}

# Validate every target before changing any of them. Never terminate a process.
[[ "$HOME" = /* && "$HOME" != / && -O "$HOME" && ! -L "$HOME" ]] || fail '主目录不可核实'
check_idle
app_id="$(check_app)"
data_id="$(check_data)"
widget_id="$(check_widget)"
for i in "${!LABELS[@]}"; do
  jobs[$i]="$(job_state "${LABELS[$i]}")"
done

for i in "${!LABELS[@]}"; do
  label="${LABELS[$i]}"
  if [[ "${jobs[$i]}" = loaded:* ]]; then
    [ "$(job_state "$label")" = "${jobs[$i]}" ] || fail '已加载任务已变化'
    run /bin/launchctl bootout "$DOMAIN/$label" || fail '后台任务注销失败，保留文件'
    if [ "$DRY_RUN" = 0 ]; then jobs[$i]="${jobs[$i]#loaded:}"; fi
  fi
done
check_idle
for i in "${!LABELS[@]}"; do
  current="$(job_state "${LABELS[$i]}")"
  [ "$current" = "${jobs[$i]}" ] || fail '后台任务尚未注销或文件已变化'
done
if [ -n "$app_id" ]; then [ "$(check_app)" = "$app_id" ] || fail '安装包已变化'; fi
if [ -n "$data_id" ]; then [ "$(check_data)" = "$data_id" ] || fail '数据目录已变化'; fi
for i in "${!LABELS[@]}"; do
  if [ -n "${jobs[$i]}" ]; then run /bin/rm -f -- "$AGENTS/${LABELS[$i]}.plist"; fi
done
[ "$(check_widget)" = "$widget_id" ] || fail '小组件快照已变化'
if [ -n "$widget_id" ]; then run /bin/rm -f -- "$WIDGET"; fi
if [ -n "$app_id" ]; then run /bin/rm -rf -- "$TARGET"; fi
if [ -n "$data_id" ]; then run /bin/rm -rf -- "$SUPPORT"; fi
if [ "$DRY_RUN" = 1 ]; then info '预览完成，未删除任何文件'; else info '卸载完成'; fi
