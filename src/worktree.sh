# $1 contains the Python script, $2 the root of the worktree and $3 its Git directory. Report "off"
# if the server cannot notify about changes.
program=$1
shift
if ! command -v python3 >/dev/null || network "$1" || network "$2"; then
    echo off
    exit
fi
exec python3 -c "$program" "$@"
