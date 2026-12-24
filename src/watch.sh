# $1 is the program for Python, and the rest are files. Ends when the input closes.
program=$1
shift
poll=
command -v python3 >/dev/null || poll=1
for f; do
    # Changes made on another computer are not reported for these.
    case $(stat -f -c %T -- "$(dirname -- "$f")" 2>/dev/null) in
        nfs*|fuse*|smb*|cifs*|afs*|v9fs|9p*|lustre*|ceph*) poll=1 ;;
    esac
done
[ "$poll" ] || exec python3 -c "$program" "$@"
exec 3<&0
(cat <&3 >/dev/null; kill $$) &
old=
while :; do
    new=$(for f; do printf '%s\t%s\n' "$(stat -L -c '%.9Y %s' -- "$f" 2>/dev/null || echo -)" "$f"; done)
    [ "$new" = "$old" ] || printf '%s\n' "$new"
    old=$new
    sleep 5
done
