import ctypes, os, select, struct, sys, time
libc = ctypes.CDLL(None, use_errno=True)
fd = libc.inotify_init1(os.O_CLOEXEC)
MASK = 0x8 | 0x80 | 0x40 | 0x200  # CLOSE_WRITE, MOVED_TO, MOVED_FROM, DELETE
files = {os.path.abspath(p) for p in sys.argv[1:]}
dirs = {}
for d in {os.path.dirname(p) for p in files}:
    wd = libc.inotify_add_watch(fd, os.fsencode(d), MASK)
    if wd < 0:
        sys.exit(f"inotify: {os.strerror(ctypes.get_errno())}: {d}")
    dirs[wd] = d

def report(paths):
    for p in sorted(paths):
        try:
            s = os.stat(p)
            line = f"{s.st_mtime_ns} {s.st_size}\t{p}\n"
        except FileNotFoundError:
            line = f"-\t{p}\n"
        sys.stdout.buffer.write(os.fsencode(line))
    sys.stdout.buffer.flush()

report(files)
while True:
    ready, _, _ = select.select([0, fd], [], [])
    if 0 in ready and not os.read(0, 4096):
        break
    if fd in ready:
        time.sleep(0.1)
        buf, i, hit = os.read(fd, 65536), 0, set()
        while i < len(buf):
            wd, mask, _, n = struct.unpack_from("iIII", buf, i)
            name = os.fsdecode(buf[i + 16:i + 16 + n].rstrip(b"\0"))
            if mask & 0x4000:  # queue overflow
                hit |= files
            hit.add(os.path.join(dirs.get(wd, ""), name))
            i += 16 + n
        report(hit & files)
