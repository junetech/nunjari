# Test whether the file system at $1 can miss notifications for changes on other computers.
network() {
    case $(stat -f -c %T -- "$1" 2>/dev/null) in
        nfs*|fuse*|smb*|cifs*|afs*|v9fs|9p*|lustre*|ceph*) return 0 ;;
    esac
    return 1
}
