# Inspect only the named folders. Never run TeX or source a project file.
top=$1 sources=$2
shift 2
export LC_ALL=C
remaining=256
records=8
metadata=24
text() {
    [ -f "$1" ] && [ ! -L "$1" ] && [ -r "$1" ] || return
    case "$1" in
        *.fls) [ "$records" -gt 0 ] || return; records=$((records - 1)); size=262144 ;;
        *) [ "$metadata" -gt 0 ] || return; metadata=$((metadata - 1)); size=65536 ;;
    esac
    # A NUL cannot occur in a path. Keep it out of the text records as well.
    printf 't%s\0' "$1"
    head -c "$size" -- "$1" | tr '\000' ' '
    printf '\0'
}
# Check every component below the project boundary, including intermediate links.
safe() {
    path=$1
    while [ "$path" != "$top" ]; do
        [ "$path" != / ] || return 1
        [ -n "$path" ] && [ ! -L "$path" ] || return 1
        path=${path%/*}
        [ -n "$path" ] || path=/
    done
}
while [ "$sources" -gt 0 ]; do
    if safe "$1"; then
        case "$1" in
            *.synctex.gz)
                if [ -f "$1" ] && [ -r "$1" ] && [ "$metadata" -gt 0 ]; then
                    metadata=$((metadata - 1))
                    printf 't%s\0' "$1"
                    head -c 65536 -- "$1" | gzip -dc 2>/dev/null | head -c 65536 | tr '\000' ' '
                    printf '\0'
                fi ;;
            *) text "$1" ;;
        esac
    fi
    shift
    sources=$((sources - 1))
done
for dir do
    safe "$dir" && [ -d "$dir" ] || continue
    dir=${dir%/}
    text "$dir/.latexmkrc"
    text "$dir/latexmkrc"
    if [ ! -L "$dir/.vscode" ]; then text "$dir/.vscode/settings.json"; fi
    for f in "$dir"/*.fls; do text "$f"; done
    for f in "$dir"/*.[pP][dD][fF] "$dir"/*.synctex.gz; do
        [ -f "$f" ] && [ ! -L "$f" ] || continue
        if [ "$remaining" -le 0 ]; then printf 'x\0'; exit 0; fi
        printf 'f%s\0' "$f"
        remaining=$((remaining - 1))
    done
done
exit 0
