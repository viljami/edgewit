/* Loaded into a node with LD_PRELOAD: writes down what the node asks of its disk, one line per call in $DISK_DIR/calls,
 * and fails its writes to files with ENOSPC, after half of the bytes, while $DISK_DIR/full exists. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

static const char *in_dir(char *path, const char *file) {
    const char *dir = getenv("DISK_DIR");
    snprintf(path, PATH_MAX, "%s/%s", dir ? dir : "", file);
    return path;
}

static void note(const char *call, const char *path) {
    char calls[PATH_MAX], line[PATH_MAX + 16];
    int length = snprintf(line, sizeof line, "%s %s\n", call, path), error = errno;
    int fd = syscall(SYS_openat, AT_FDCWD, in_dir(calls, "calls"), O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0644);
    if (fd < 0 || syscall(SYS_write, fd, line, length) != length) abort();
    close(fd);
    errno = error;
}

/* The path `fd` was opened by. */
static void note_fd(const char *call, int fd) {
    char link[64], path[PATH_MAX];
    snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
    ssize_t length = readlink(link, path, sizeof path - 1);
    path[length > 0 ? length : 0] = 0;
    note(call, path);
}

static int is_file(int fd) {
    struct stat found;
    return fstat(fd, &found) == 0 && S_ISREG(found.st_mode);
}

ssize_t write(int fd, const void *bytes, size_t count) {
    char full[PATH_MAX];
    if (!is_file(fd)) return syscall(SYS_write, fd, bytes, count);
    if (syscall(SYS_faccessat, AT_FDCWD, in_dir(full, "full"), F_OK) == 0) {
        if (count > 1) return syscall(SYS_write, fd, bytes, count / 2);
        errno = ENOSPC;
        return -1;
    }
    ssize_t written = syscall(SYS_write, fd, bytes, count);
    note_fd("write", fd);
    return written;
}

int ftruncate64(int fd, off64_t length) {
    int result = syscall(SYS_ftruncate, fd, length);
    note_fd("write", fd);
    return result;
}

int fsync(int fd) {
    int result = syscall(SYS_fsync, fd);
    if (result == 0) note_fd("sync", fd);
    return result;
}

int fdatasync(int fd) {
    int result = syscall(SYS_fdatasync, fd);
    if (result == 0) note_fd("sync", fd);
    return result;
}

int open64(const char *path, int flags, ...) {
    va_list rest;
    va_start(rest, flags);
    int mode = flags & O_CREAT ? va_arg(rest, int) : 0;
    va_end(rest);
    int is_new = flags & O_CREAT && syscall(SYS_faccessat, AT_FDCWD, path, F_OK) != 0;
    int fd = syscall(SYS_openat, AT_FDCWD, path, flags, mode);
    if (fd >= 0 && is_new) note("create", path);
    return fd;
}

int mkdir(const char *path, mode_t mode) {
    int result = syscall(SYS_mkdirat, AT_FDCWD, path, mode);
    if (result == 0) note("create", path);
    return result;
}

int rename(const char *from, const char *to) {
    int result = syscall(SYS_renameat2, AT_FDCWD, from, AT_FDCWD, to, 0);
    if (result == 0) {
        note("from", from);
        note("to", to);
    }
    return result;
}

int unlink(const char *path) {
    int result = syscall(SYS_unlinkat, AT_FDCWD, path, 0);
    if (result == 0) note("unlink", path);
    return result;
}
