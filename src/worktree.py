import ctypes, errno, os, select, struct, subprocess, sys, time

top, git_dir = sys.argv[1:3]
quiet, longest = map(float, sys.argv[3:5])
libc = ctypes.CDLL(None, use_errno=True)
fd = libc.inotify_init1(os.O_CLOEXEC)
# ATTRIB, CLOSE_WRITE, MOVED_FROM, MOVED_TO, CREATE, DELETE, ONLYDIR
MASK = 0x4 | 0x8 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000000
GONE, OVERFLOW, STOPPED, IS_DIR = 0x40 | 0x200, 0x4000, 0x8000, 0x40000000
dirs = {}
known = {}

def say(word):
    print(word, flush=True)

def watch(d):
    wd = libc.inotify_add_watch(fd, os.fsencode(d), MASK)
    if wd >= 0:
        dirs[wd] = d
    elif ctypes.get_errno() in (errno.ENOSPC, errno.EMFILE, errno.ENOMEM):
        # The limit of the server is reached.
        say("off")
        sys.exit()

def ignored(paths):
    new = [p for p in paths if p not in known]
    if new:
        command = ["git", "-C", top, "-c", "core.fsmonitor=false", "check-ignore", "-z", "--stdin"]
        text = b"".join(os.fsencode(p) + b"\0" for p in new)
        done = subprocess.run(command, input=text, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        hits = set(done.stdout.split(b"\0"))
        known.update((p, os.fsencode(p) in hits) for p in new)
    return {p for p in paths if known[p]}

# Watch folders and the folders below them, except ignored folders and other repositories.
def watch_all(level):
    while level:
        below = []
        for d in level:
            try:
                entries = list(os.scandir(d))
            except OSError:
                continue
            if d != top and any(e.name == ".git" for e in entries):
                continue
            watch(d)
            below += [e.path for e in entries if e.name != ".git" and e.is_dir(follow_symlinks=False)]
        skip = ignored(below)
        level = [d for d in below if d not in skip]

def forget(d):
    for wd, path in list(dirs.items()):
        if path == d or path.startswith(d + "/"):
            libc.inotify_rm_watch(fd, wd)
            del dirs[wd]

# Whether the events may change the output of Git.
def matters(buf):
    paths, new, changed, again = [], [], False, False
    i = 0
    while i < len(buf):
        wd, mask, _, n = struct.unpack_from("iIII", buf, i)
        name = os.fsdecode(buf[i + 16:i + 16 + n].rstrip(b"\0"))
        i += 16 + n
        if mask & OVERFLOW:
            again = True
        if mask & STOPPED:
            dirs.pop(wd, None)
        d = dirs.get(wd)
        if d is None or not name:
            continue
        path = os.path.join(d, name)
        if d == git_dir or d.startswith(git_dir + "/"):
            if name in ("index", "HEAD"):
                changed = True
                known.clear()
            continue
        if name == ".git":
            continue
        if name == ".gitignore":
            again = True
        paths.append(path)
        if mask & IS_DIR:
            if mask & GONE:
                forget(path)
            else:
                new.append(path)
    if again:
        known.clear()
        watch_all([top])
        return True
    skip = ignored(paths)
    watch_all([d for d in new if d not in skip])
    return changed or any(p not in skip for p in paths)

watch(git_dir)
watch(os.path.join(git_dir, "logs"))
watch_all([top])
# Something may have changed before this point.
say("changed")
first = last = None
while True:
    now = time.monotonic()
    due = None if first is None else min(last + quiet, first + longest)
    if due is not None and now >= due:
        say("changed")
        first = due = None
    ready, _, _ = select.select([0, fd], [], [], None if due is None else due - now)
    if 0 in ready and not os.read(0, 4096):
        break
    if fd in ready:
        time.sleep(0.1)
        if matters(os.read(fd, 65536)):
            last = time.monotonic()
            first = first or last
