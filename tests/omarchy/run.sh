#!/bin/bash
# Exercise the widget installer without reaching a real bar or the user's configuration.
set -euo pipefail
cd "$(dirname "$0")/../.."
id=io.github.mattvv.unifi-remote
bar=$PWD/omarchy/unifi-remote-bar
jq -e --arg id "$id" '.id == $id and (.kinds | index("bar-widget") != null) and .entryPoints.barWidget == "Panel.qml"' \
    "omarchy/$id/manifest.json" >/dev/null
[[ -s omarchy/$id/Panel.qml ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export XDG_CONFIG_HOME="$work/test config" UNIFI_REMOTE_WIDGET="$PWD/omarchy/$id"
link=$XDG_CONFIG_HOME/omarchy/plugins/$id
export PATH="$work:$PATH" log="$work/commands"
cat > "$work/omarchy" <<'MOCK'
#!/bin/bash
set -eu
echo "$*" >> "$log"
case "$*" in
    'plugin list --json')
        echo '[{"id":"io.github.mattvv.unifi-remote"}]' ;;
    'bar put io.github.mattvv.unifi-remote --before omarchy.network')
        [[ ${reject:-} != put ]] ;;
    'plugin disable io.github.mattvv.unifi-remote')
        [[ ${reject:-} != disable ]] ;;
    *) exit 3 ;;
esac
MOCK
chmod +x "$work/omarchy"
rejects() {
    if "$bar" "$@" 2>/dev/null; then echo "unexpected success: $*" >&2; exit 1; fi
}

"$bar" --remove
rejects --other
rejects --remove extra
UNIFI_REMOTE_WIDGET="$work/missing" rejects
[[ ! -e $log && ! -L $link ]]

reject=put rejects
[[ ! -L $link ]]
"$bar"
"$bar"
reject=put rejects
reject=disable rejects --remove
[[ -L $link && $(readlink -- "$link") == "$UNIFI_REMOTE_WIDGET" ]]
"$bar" --remove
"$bar" --remove
[[ ! -L $link ]]
[[ $(grep -c '^bar put ' "$log") == 4 && $(grep -c '^plugin disable ' "$log") == 2 ]]

: > "$log"
ln -s "$work/elsewhere" "$link"
rejects
rejects --remove
[[ $(readlink -- "$link") == "$work/elsewhere" && ! -s $log ]]
unlink "$link"
mkdir "$link"
rejects
rejects --remove
[[ -d $link && ! -L $link && ! -s $log ]]
echo "Omarchy bar installer passed"
