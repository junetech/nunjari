# Whether $1 is on a file system where notifications can miss changes made on other computers.
network() {
    case $(stat -f -c %T -- "$1" 2>/dev/null) in
        nfs*|fuse*|smb*|cifs*|afs*|v9fs|9p*|lustre*|ceph*) return 0 ;;
    esac
    return 1
}
