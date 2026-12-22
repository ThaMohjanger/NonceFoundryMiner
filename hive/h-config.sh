#!/usr/bin/env bash
qtmc_config() {
    local login="$CUSTOM_TEMPLATE" pool="${CUSTOM_URL:-noncefoundry.online:3443}"
    local wallet="${login%%.*}" rig="${WORKER_NAME:-rig}" list=all opt tmp
    local -a args=() opts=()
    [[ $login != *.* ]] || rig="${login#*.}"
    [[ $wallet =~ ^qtmc1[0-9a-f]{40}$ ]] || { echo "Expected %WAL%.%WORKER_NAME% with a QTMC address" >&2; return 1; }
    rig=${rig//[^a-zA-Z0-9_-]/_}
    [[ $pool =~ ^(stratum\+(ssl|tls|tcp)://)?[a-zA-Z0-9.-]+:[0-9]{1,5}$ ]] || { echo "Expected one pool host:port" >&2; return 1; }
    read -ra opts <<< "${CUSTOM_USER_CONFIG//$'\n'/ }"
    for opt in "${opts[@]}"; do
        case "$opt" in
            devices=*) list=${opt#devices=} ;;
            --portable|--no-tune) args+=("$opt") ;;
            *) echo "Unsupported setting: $opt" >&2; return 1 ;;
        esac
    done
    [[ $list == all || $list =~ ^[0-9]+(,[0-9]+)*$ ]] || return 1
    tmp=$(mktemp "$CUSTOM_CONFIG_FILENAME.XXXXXX") || return 1
    printf '%s\n' "$wallet" "${rig:0:24}" "$pool" "$list" "${args[@]}" >"$tmp" && mv -f "$tmp" "$CUSTOM_CONFIG_FILENAME"
}
qtmc_config || return 1
