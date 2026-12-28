# $1 is the Python script, $2 the worktree root, and $3 the Git directory.
# Report "off" if the server cannot send change notifications.
program=$1
shift
if ! command -v python3 >/dev/null || network "$1" || network "$2"; then
    echo off
    exit
fi
exec python3 -c "$program" "$@"
