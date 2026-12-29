#!/bin/bash
# Never run during build or test. No default installation or automatic launch.
set -euo pipefail
umask 077
usage() {
    cat <<'HELP'
用法
  rust/scripts/install.sh --verify-only
  rust/scripts/install.sh --dry-run [--adopt-local-clients 列表]
  rust/scripts/install.sh --rehearse [--adopt-local-clients 列表]
  rust/scripts/install.sh --rehearse-rollback [--adopt-local-clients 列表]
  rust/scripts/install.sh --install [--quit] [--adopt-local-clients 列表] [--launch]

只接收经验证的 Rust 正式构建。--install 先备份配置、历史和原应用再安装。
--dry-run 仅校验候选包并显示安装步骤，不访问用户配置、运行进程或正式安装。
--quit 仅请求停止正式版前台进程。--launch 在校验后启动新版，会启用已配置的后台任务。
--adopt-local-clients 仅在显式指定时沿用有有效快照的本机客户端。列表限 codex,trae,workbuddy 或其不重复子集。
两种演练均在私有临时目录完成，不操作本机安装、账户、登录项或启动任务。
HELP
}
fail() { printf '安装中止，%s\n' "$*" >&2; exit 1; }
mode="${1:-}"
case "$mode" in
    ''|--help|-h) usage; exit 0 ;;
    --verify-only|--dry-run|--rehearse|--rehearse-rollback|--install) shift ;;
    *) usage >&2; exit 2 ;;
esac
quit=0
launch=0
adopt=''
while [ "$#" -gt 0 ]; do
    arg="$1"; shift
    case "$arg" in
        --quit|--launch)
            [ "$mode" = --install ] || fail '演练或验证模式不能启用安装操作'
            if [ "$arg" = --quit ]; then quit=1; else launch=1; fi ;;
        --adopt-local-clients)
            [ "$mode" != --verify-only ] && [ -z "$adopt" ] && [ "$#" -gt 0 ] ||
                fail '请显式指定一次本机客户端列表'
            [[ "$1" =~ ^(codex|trae|workbuddy)(,(codex|trae|workbuddy))*$ ]] || fail '本机客户端列表无效'
            IFS=, read -ra clients <<< "$1"; shift
            for client in "${clients[@]}"; do
                case ",$adopt," in *",$client,"*) fail '请勿重复指定本机客户端' ;; esac
                adopt="${adopt:+$adopt,}$client"
            done ;;
        *) usage >&2; exit 2 ;;
    esac
done
RUST="$(cd "$(dirname "$0")/.." && pwd -P)"
output="${AQB_OUTPUT_DIR:-$RUST/../dist/rust}"
source_app="$output/AgentQuotaBar.app"
get_plist() { /usr/bin/plutil -extract "$2" raw -o - "$1"; }
verify_bundle() {
    local bundle="$1" info="$1/Contents/Info.plist"
    [ ! -L "$bundle" ] && [ -d "$bundle" ] && [ ! -L "$bundle/Contents" ] && [ ! -L "$info" ] || return 1
    [ ! -L "$bundle/Contents/MacOS" ] && [ ! -L "$bundle/Contents/MacOS/AgentQuotaBar" ] && [ -x "$bundle/Contents/MacOS/AgentQuotaBar" ] || return 1
    [ "$(get_plist "$info" CFBundleExecutable)" = AgentQuotaBar ] || return 1
    [ "$(get_plist "$info" CFBundleIdentifier)" = com.tommin.agentquotabar ] || return 1
    [ "$(get_plist "$info" CFBundleName)" = AgentQuotaBar ] && [ "$(get_plist "$info" CFBundlePackageType)" = APPL ] || return 1
    /usr/bin/codesign --verify --strict --deep "$bundle"
}
verify_previous() {
    local info="$1/Contents/Info.plist" res="$1/Contents/Resources" old_build new_build
    verify_bundle "$1" || return 1
    old_build="$(get_plist "$info" CFBundleVersion)" || return 1
    new_build="$(get_plist "$source_app/Contents/Info.plist" CFBundleVersion)" || return 1
    [[ "$old_build" =~ ^[0-9]+$ ]] && [ "$old_build" -le "$new_build" ] || return 1
    [ ! -L "$res" ] && [ -x "$res/checkin-background.sh" ] || return 1
    if get_plist "$info" AQBRuntime >/dev/null 2>&1; then
        [ "$(get_plist "$info" AQBRuntime)" = rust ] && [ "$(get_plist "$info" AQBBuildFlavor)" = production ]
    else
        [ -s "$res/collector.js" ] && [ -s "$res/workbuddy-key/main.js" ]
    fi
}
verify_release() {
    local info="$1/Contents/Info.plist" res="$1/Contents/Resources" item file
    local widget="$1/Contents/PlugIns/AgentQuotaWidget.appex/Contents"
    [ ! -L "$1/Contents" ] && verify_bundle "$1" || return 1
    # Ad hoc signing attests bundle integrity, not the origin of its contents.
    # Validate every auxiliary file and refuse links, unexpected helpers or tools.
    (cd "$1/Contents" && /usr/bin/find . ! -type d -print0) |
    while IFS= read -r -d '' item; do
        [ -f "$1/Contents/$item" ] && [ ! -L "$1/Contents/$item" ] || exit 1
        case "$item" in
            ./Info.plist|./MacOS/AgentQuotaBar|./_CodeSignature/CodeResources) ;;
            ./Resources/AppIcon.icns|./Resources/TheSVG-NOTICE.txt|./Resources/checkin-background.sh) ;;
            ./Resources/ClientCompatibility/collector.js|./Resources/ClientCompatibility/trae-crypto.js) ;;
            ./Resources/ClientCompatibility/workbuddy-key/main.js|./Resources/ClientCompatibility/workbuddy-key/package.json) ;;
            ./PlugIns/AgentQuotaWidget.appex/Contents/Info.plist|./PlugIns/AgentQuotaWidget.appex/Contents/MacOS/AgentQuotaWidget|./PlugIns/AgentQuotaWidget.appex/Contents/_CodeSignature/CodeResources) ;;
            ./PlugIns/AgentQuotaWidget.appex/Contents/Resources/AppIcon.png) ;;
            *) exit 1 ;;
        esac
    done || return 1
    [ "$(get_plist "$info" AQBRuntime)" = rust ] && [ "$(get_plist "$info" AQBBuildFlavor)" = production ] || return 1
    cmp -s "$info" "$RUST/Resources/Info.plist" || return 1
    cmp -s "$res/AppIcon.icns" "$RUST/../Resources/AppIcon.icns" || return 1
    cmp -s "$res/TheSVG-NOTICE.txt" "$RUST/../Resources/TheSVG/NOTICE.txt" || return 1
    [ -x "$res/checkin-background.sh" ] && cmp -s "$res/checkin-background.sh" "$RUST/Resources/checkin-background.sh" || return 1
    for file in collector.js trae-crypto.js workbuddy-key/main.js workbuddy-key/package.json; do
        [ -s "$res/ClientCompatibility/$file" ] && cmp -s "$res/ClientCompatibility/$file" "$RUST/../collector/$file" || return 1
    done
    if [ -e "$1/Contents/PlugIns" ]; then
        [ -x "$widget/MacOS/AgentQuotaWidget" ] || return 1
        cmp -s "$widget/Resources/AppIcon.png" "$RUST/../Resources/AppIcon.png" || return 1
        [ "$(get_plist "$widget/Info.plist" CFBundleExecutable)" = AgentQuotaWidget ] || return 1
        [ "$(get_plist "$widget/Info.plist" CFBundleIdentifier)" = com.tommin.agentquotabar.widget ] || return 1
        for item in CFBundleVersion CFBundleShortVersionString LSMinimumSystemVersion; do
            [ "$(get_plist "$widget/Info.plist" "$item")" = "$(get_plist "$info" "$item")" ] || return 1
        done
        /usr/bin/lipo -verify_arch "$(uname -m)" "$widget/MacOS/AgentQuotaWidget" || return 1
    fi
    /usr/bin/lipo -verify_arch "$(uname -m)" "$1/Contents/MacOS/AgentQuotaBar"
}
verify_release "$source_app" || fail '请先构建并校验本机架构的正式应用包'
if [ "$mode" = --verify-only ]; then printf '%s\n' '正式包标识、版本、资源、架构及签名均已验证'; exit 0; fi
if [ "$mode" = --dry-run ]; then
    info="$source_app/Contents/Info.plist"
    printf '正式候选包 %s build %s，%s，签名与资源校验通过\n' "$(get_plist "$info" CFBundleShortVersionString)" "$(get_plist "$info" CFBundleVersion)" "$(uname -m)"
    if [ -d "$source_app/Contents/PlugIns" ]; then printf '%s\n' '已包含并校验 Widget'; fi
    if [ -n "$adopt" ]; then printf '换包后、启动前将核验并沿用本机客户端 %s。\n' "$adopt"; fi
    printf '%s\n' '计划先备份并核对配置、历史数据和现有安装包。' \
        '确认没有正在写入的任务后，才会替换 /Applications/AgentQuotaBar.app。' \
        '替换后重新检查签名和数据，校验失败时恢复原应用。' \
        '本次只检查候选包，未读取真实数据，未执行安装、启动或服务变更。'
    exit 0
fi

fixture=''
main_exe='/Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar'
old_script='/Applications/AgentQuotaBar.app/Contents/Resources/checkin-background.sh'
jobs=(com.agentquota.usage com.agentquota.checkin)
if [ "$mode" = --install ]; then
    [ "$(id -u)" != 0 ] || fail '请直接使用登录用户，不要以 root 身份执行'
    [ -z "${AGENT_QUOTA_CONFIG+x}" ] || fail '请勿带自定义配置路径安装正式版'
    [ -n "${HOME:-}" ] && [ "$HOME" != / ] && [ -d "$HOME" ] || fail '用户目录无效'
    apps=/Applications
    data="$HOME/.config/agent-quota"
    agents="$HOME/Library/LaunchAgents"
    archives="$HOME/Library/Application Support/AgentQuotaBar-Backups"
    case ",$adopt," in
        *,trae,*|*,workbuddy,*)
            [ -x /opt/homebrew/bin/node ] || [ -x /usr/local/bin/node ] ||
                fail '兼容模式未找到受支持的 Node.js，未更改原安装' ;;
    esac
else
    fixture="$(mktemp -d "${TMPDIR:-/tmp}/aqb-rehearsal.XXXXXX")"
    apps="$fixture/Applications"
    data="$fixture/data"
    agents="$fixture/LaunchAgents"
    archives="$fixture/backups"
    mkdir -p "$apps" "$data/history" "$data/agents" "$agents"
    printf '%s\n' '{"checkin":{"auto":false,"doubao":{"state":"pending","date":"2026-12-28"}},"providers":{"codex":{"enabled":true},"trae":{"enabled":true},"workbuddy":{"enabled":true}}}' > "$data/config.json"
    printf '%s\n' '{"entries":[]}' > "$data/history.json"
    printf '%s\n' '{"days":{}}' > "$data/local-usage.json"
    printf '%s\n' '{}' > "$data/usage.json"
    printf '%s\n' '{"providers":[{"id":"trae","status":"ok","metrics":[{"kind":"credit","value":1}]},{"id":"workbuddy","status":"ok","metrics":[{"kind":"credit","value":1}]},{"id":"codex","status":"ok","metrics":[{"kind":"percent","remainingPercent":10}]}]}' > "$data/last-snapshot.json"
    printf '%s\n' '{}' > "$data/history/2026-01-01.json"
    printf '%s\n' '{}' > "$data/agents/fixture.json"
    /usr/bin/ditto "$source_app" "$apps/AgentQuotaBar.app"
    # Signed, inert build 75 fixture. Never run the fixture, old helper or
    # launchctl. Only exercise their compatibility metadata and file paths.
    legacy="$apps/AgentQuotaBar.app/Contents"
    /usr/bin/plutil -remove AQBRuntime "$legacy/Info.plist"
    /usr/bin/plutil -remove AQBBuildFlavor "$legacy/Info.plist"
    /usr/bin/plutil -replace CFBundleVersion -string 75 "$legacy/Info.plist"
    mkdir -p "$legacy/Resources/workbuddy-key"
    printf '%s\n' '// fixture' > "$legacy/Resources/collector.js"
    printf '%s\n' '// fixture' > "$legacy/Resources/workbuddy-key/main.js"
    /usr/bin/codesign --force --sign - --timestamp=none "$apps/AgentQuotaBar.app"
    for label in "${jobs[@]}"; do
        plist="$agents/$label.plist"
        /usr/bin/plutil -create xml1 "$plist"
        /usr/bin/plutil -insert Label -string "$label" "$plist"
        if [ "$label" = com.agentquota.checkin ]; then
            /usr/bin/plutil -insert ProgramArguments -json "[\"/bin/zsh\",\"$old_script\"]" "$plist"
            /usr/bin/plutil -insert StartCalendarInterval -json '{"Minute":0}' "$plist"
        else
            /usr/bin/plutil -insert ProgramArguments -json "[\"$main_exe\",\"--usage-sample\"]" "$plist"
            /usr/bin/plutil -insert StartInterval -integer 300 "$plist"
        fi
    done
fi
target="$apps/AgentQuotaBar.app"
[ -d "$apps" ] && [ -w "$apps" ] && [ ! -L "$apps" ] || fail '应用程序目录不可写或是链接'
[ ! -L "$data" ] && [ ! -L "$archives" ] && [ ! -L "$target" ] && [ ! -L "$agents" ] || fail '拒绝替换符号链接'
[ "$(cd "$output" && pwd -P)" != "$(cd "$apps" && pwd -P)" ] || fail '来源必须为独立构建目录'
had_app=0
old_id=''
if [ -e "$target" ]; then
    verify_previous "$target" || fail '原应用不属于已知版本、版本更高或签名异常，未覆盖'
    old_id="$(/usr/bin/stat -f '%d:%i' "$target")"
    had_app=1
fi
stage="$(mktemp -d "$apps/.agentquotabar.XXXXXX")"
candidate="$stage/AgentQuotaBar.app"
old="$stage/old"
publishing=0
committed=0
migrated=0
lock=''
cleanup() {
    local status=$?
    trap - EXIT INT TERM HUP
    if [ "$committed" = 0 ]; then
        if [ "$publishing" = 1 ] && [ ! -e "$candidate" ] && [ -e "$target" ]; then
            if [ -L "$target" ] || [ "$(/usr/bin/stat -f '%d:%i' "$target")" != "$candidate_id" ]; then
                printf '目标已被其他进程替换，请保留恢复目录 %s\n' "$stage" >&2
                exit 1
            fi
            mv "$target" "$candidate" || { printf '请保留恢复目录 %s\n' "$stage" >&2; exit 1; }
        fi
        if [ -d "$old" ]; then
            if [ -e "$target" ] || [ -L "$target" ] || ! mv "$old" "$target" || ! verify_previous "$target"; then
                printf '自动恢复未完成，请保留 %s 和私有备份\n' "$stage" >&2
                exit 1
            fi
            if [ "$mode" = --rehearse-rollback ]; then
                [ "$(get_plist "$target/Contents/Info.plist" CFBundleVersion)" = 75 ] && verify_state ||
                    fail '回滚后的包或隔离数据与原件不符'
            fi
            printf '%s\n' '原安装包已恢复并通过签名校验'
        elif [ "$mode" = --rehearse-rollback ] && [ "$publishing" = 1 ]; then
            fail '未找到需要恢复的原安装包'
        fi
    fi
    rm -rf -- "$stage"
    if [ -n "$lock" ]; then rmdir "$lock" || true; fi
    if [ -n "$fixture" ]; then rm -rf -- "$fixture"; fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
mkdir -p "$archives"
chmod 700 "$archives"
touch "$archives/.metadata_never_index"
mkdir "$archives/.installing" || fail '另一次安装未结束，请检查安装锁'
lock="$archives/.installing"
/usr/bin/ditto "$source_app" "$candidate"
verify_release "$candidate" || fail '候选包复制后校验失败'
candidate_id="$(/usr/bin/stat -f '%d:%i' "$candidate")"
backup="$(mktemp -d "$archives/$(date +%Y%m%d-%H%M%S).XXXXXX")"
mkdir -p "$backup/data" "$backup/LaunchAgents"
# A same-label job with another executable is not ours to replace. Never
# bootstrap, remove, or edit a job here. The installed app handles migration.
verify_job() {
    local file="$1" label="$2" exe arg
    [ "$(get_plist "$file" Label)" = "$label" ] || return 1
    exe="$(get_plist "$file" ProgramArguments.0)" || return 1
    arg="$(get_plist "$file" ProgramArguments.1)" || return 1
    if get_plist "$file" ProgramArguments.2 >/dev/null 2>&1; then return 1; fi
    if get_plist "$file" Program >/dev/null 2>&1; then
        [ "$(get_plist "$file" Program)" = "$exe" ] || return 1
    fi
    if [ "$label" = com.agentquota.checkin ]; then
        [ "$(get_plist "$file" StartCalendarInterval.Minute)" = 0 ] || return 1
        { [ "$exe" = /bin/zsh ] && [ "$arg" = "$old_script" ]; } ||
            { [ "$exe" = "$main_exe" ] && [ "$arg" = --checkin-background ]; }
    else
        [ "$exe" = "$main_exe" ] && [ "$arg" = --usage-sample ]
    fi
}
for label in "${jobs[@]}"; do
    plist="$agents/$label.plist"
    [ ! -L "$plist" ] || fail '后台任务配置为符号链接'
    if [ -e "$plist" ]; then
        [ -f "$plist" ] && verify_job "$plist" "$label" || fail '存在不匹配的同名后台任务，已停止安装'
        install -m 600 "$plist" "$backup/LaunchAgents/$label.plist"
    fi
done
# Save only app state and user-authored agent definitions. Never copy session logs or old backups.
files=(config.json history.json usage.json local-usage.json local-usage.json.previous-zone last-snapshot.json status-cache.json)
for dir in history agents; do
    [ ! -L "$data/$dir" ] || fail '历史或本地服务目录是链接'
    if [ -d "$data/$dir" ]; then
        mkdir "$backup/data/$dir"
        for item in "$data/$dir/"*.json; do
            if [ -e "$item" ] || [ -L "$item" ]; then files+=("$dir/${item##*/}"); fi
        done
    fi
done
for rel in "${files[@]}"; do
    [ ! -L "$data/$rel" ] || fail '配置或历史中存在符号链接，未覆盖'
    if [ -e "$data/$rel" ]; then
        [ -f "$data/$rel" ] || fail '状态文件格式异常'
        install -m 600 "$data/$rel" "$backup/data/$rel"
    fi
done
verify_adoption() {
    # Compare the entire dictionary, including unknown keys and pending claims.
    # Do not echo the preferences, pass them on the command line, or log errors.
    /usr/bin/osascript -l JavaScript - "$backup/data/config.json" "$data/config.json" "$adopt" >/dev/null 2>&1 <<'JXA'
ObjC.import("Foundation")
function run(args) {
    function read(path) {
        const data = $.NSData.dataWithContentsOfFile(path)
        return $.NSJSONSerialization.JSONObjectWithDataOptionsError(data, 1, null)
    }
    const expected = read(args[0])
    const providers = expected.objectForKey("providers")
    args[2].split(",").forEach(function(id) {
        const cfg = providers.objectForKey(id)
        if (id === "codex") cfg.setObjectForKey($.NSNumber.numberWithBool(true), "useLocalLogin")
        else cfg.setObjectForKey($("installed"), "clientMode")
    })
    if (!expected.isEqualToDictionary(read(args[1]))) throw Error()
}
JXA
}
verify_state() {
    local rel item dir label plist
    [ ! -L "$data" ] && [ ! -L "$data/history" ] && [ ! -L "$data/agents" ] || return 1
    [ ! -L "$agents" ] || return 1
    for label in "${jobs[@]}"; do
        plist="$agents/$label.plist"
        [ ! -L "$plist" ] || return 1
        if [ -e "$plist" ] || [ -e "$backup/LaunchAgents/$label.plist" ]; then
            [ -f "$plist" ] && cmp -s "$plist" "$backup/LaunchAgents/$label.plist" || return 1
        fi
    done
    for rel in "${files[@]}"; do
        if [ -e "$data/$rel" ] || [ -e "$backup/data/$rel" ] || [ -L "$data/$rel" ]; then
            [ -f "$data/$rel" ] && [ ! -L "$data/$rel" ] || return 1
            if [ "$rel" = config.json ] && [ "$migrated" = 1 ]; then
                verify_adoption || return 1
            else
                cmp -s "$data/$rel" "$backup/data/$rel" || return 1
            fi
        fi
    done
    for dir in history agents; do
        for item in "$data/$dir/"*.json; do
            [ ! -L "$item" ] || return 1
            if [ -e "$item" ]; then [ -f "$backup/data/$dir/${item##*/}" ] || return 1; fi
        done
    done
    return 0
}
verify_state || fail '配置或历史在备份时有变化，请重试'
if [ -n "$adopt" ]; then
    [ -s "$backup/data/config.json" ] && [ -s "$backup/data/last-snapshot.json" ] ||
        fail '缺少旧配置或快照，无法确认本机账户'
fi
if [ "$had_app" = 1 ]; then
    /usr/bin/ditto -c -k --keepParent "$target" "$backup/previous.zip"
    chmod 600 "$backup/previous.zip"
    mkdir "$stage/verify"
    /usr/bin/ditto -x -k "$backup/previous.zip" "$stage/verify"
    verify_previous "$stage/verify/AgentQuotaBar.app" || fail '原应用备份无法通过签名验证'
    cmp -s "$target/Contents/MacOS/AgentQuotaBar" "$stage/verify/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar" || fail '原应用备份不一致'
fi
printf '配置、历史、后台任务和现有应用已完成备份校验，位置为 %s\n' "$backup"

if [ "$mode" = --install ]; then
    executable='^/Applications/AgentQuotaBar[.]app/Contents/MacOS/AgentQuotaBar'
    helper='/Applications/AgentQuotaBar[.]app/Contents/Resources/((ClientCompatibility/)?collector[.]js|checkin-background[.]sh)( |$)'
    running() {
        local status=0
        /usr/bin/pgrep -f "$1" >/dev/null || status=$?
        [ "$status" -lt 2 ] || fail '无法核实当前后台任务状态'
        [ "$status" = 0 ]
    }
    check_swap_window() {
        local role
        if [ -e "$backup/LaunchAgents/com.agentquota.checkin.plist" ]; then
            case "$(/bin/date +%M)" in
                58|59|00) fail '接近整点自动签到，请在整点过一分钟且任务结束后重试' ;;
            esac
        fi
        if running "$executable --(checkin-background|usage-sample|adopt-local-clients)( |$)|$helper"; then
            fail '采集、迁移或签到正在进行，请在任务结束后重试'
        fi
        for role in checkin usage; do
            if [ -e "$data/config.json.$role.flock" ] && /usr/sbin/lsof -t "$data/config.json.$role.flock" >/dev/null 2>&1; then
                fail '后台任务正在运行，请等待任务结束'
            fi
        done
    }
    check_swap_window
    # No broad pkill. Never interrupt a check-in or an in-flight usage sample.
    if [ "$quit" = 1 ]; then
        for pid in $(/usr/bin/pgrep -u "$(id -u)" -f "$executable$" || true); do
            [ "$(/bin/ps -p "$pid" -o command=)" = "$target/Contents/MacOS/AgentQuotaBar" ] || continue
            # A normal AppKit termination lets pending settings writes finish.
            # Never send SIGTERM or fall back to a forced termination.
            /usr/bin/osascript -l JavaScript - "$pid" "$target/Contents/MacOS/AgentQuotaBar" <<'JXA' || fail '无法请求退出，请手动退出应用后重试'
ObjC.import("AppKit")
function run(args) {
    const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(args[0]))
    if (ObjC.unwrap(app.bundleIdentifier) !== "com.tommin.agentquotabar" ||
        ObjC.unwrap(app.executableURL.path) !== args[1] || !app.terminate) {
        throw Error("无法确认应用身份或退出请求被拒绝")
    }
}
JXA
        done
    fi
    for _ in {1..30}; do
        running "$executable( |$)|$helper" || break
        sleep 0.2
    done
    if running "$executable( |$)|$helper"; then
        fail '正式应用或后台采集仍在运行，请等待任务结束后重试'
    fi
    check_swap_window
fi
verify_state || fail '备份后有新增用量或设置改动，已取消覆盖'
if [ "$had_app" = 1 ]; then
    [ ! -L "$target" ] && [ "$(/usr/bin/stat -f '%d:%i' "$target")" = "$old_id" ] &&
        verify_previous "$target" && cmp -s "$target/Contents/MacOS/AgentQuotaBar" "$stage/verify/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar" ||
        fail '备份后原安装包发生变化，已取消覆盖'
    mv "$target" "$old"
fi
[ ! -e "$target" ] && [ ! -L "$target" ] || fail '目标路径在安装期间发生变化'
publishing=1
mv "$candidate" "$target"
verify_release "$target" || fail '覆盖后的签名或资源校验失败'
verify_state || fail '安装期间历史或任务有变化，恢复原程序并保留最新数据'
if [ -n "$adopt" ]; then
    if [ "$mode" = --install ]; then
        "$target/Contents/MacOS/AgentQuotaBar" --adopt-local-clients "$adopt" ||
            fail '本机客户端迁移未完成，正在恢复原应用'
    else
        # Simulate the permitted edit to synthetic data only. Neither app,
        # local client, nor the sign-in entry point is executed in rehearsals.
        [ -n "$fixture" ] && [ "$data" = "$fixture/data" ] || fail '演练必须隔离'
        for client in "${clients[@]}"; do
            if [ "$client" = codex ]; then
                /usr/bin/plutil -insert providers.codex.useLocalLogin -bool YES "$data/config.json"
            else
                /usr/bin/plutil -insert "providers.$client.clientMode" -string installed "$data/config.json"
            fi
        done
    fi
    migrated=1
    verify_state || fail '客户端设置、签到、历史或任务不符合预期，正在恢复原程序并保留最新数据'
    printf '%s\n' '已核对指定客户端设置，其他配置、签到记录、历史及原任务均未改变'
fi
if [ "$mode" = --rehearse-rollback ]; then
    # Controlled failure after replacement. The EXIT trap must restore and reverify the old bundle.
    printf '%s\n' '演练已模拟覆盖后失败，正在回滚'
    exit 0
fi
if [ "$launch" = 1 ]; then /usr/bin/open "$target" || fail '启动失败，正在恢复原程序'; fi
committed=1
if [ "$mode" = --install ]; then printf '%s\n' '正式安装和数据校验完成'
else printf '%s\n' '隔离安装和数据校验演练完成'; fi
