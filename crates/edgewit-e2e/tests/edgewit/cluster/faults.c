/* Loaded into a node with LD_PRELOAD: makes its disk slow and its wall clock wrong, as the files `fsync_ms` and
 * `clock_s` in $FAULTS_DIR say. They are read again every 100 ms, so a test changes them while the node runs. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

static atomic_long read_at_ms = -1000;
static atomic_long fsync_ms, clock_s;

/* The real clock: `clock_gettime` below is this library's own. */
static void now(clockid_t clock, struct timespec *at) { syscall(SYS_clock_gettime, clock, at); }

static long number_in(const char *file) {
    const char *dir = getenv("FAULTS_DIR");
    char path[256], text[32];
    if (!dir) return 0;
    snprintf(path, sizeof path, "%s/%s", dir, file);
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t length = read(fd, text, sizeof text - 1);
    close(fd);
    text[length > 0 ? length : 0] = 0;
    return atol(text);
}

static void refresh(void) {
    struct timespec at;
    now(CLOCK_MONOTONIC, &at);
    long ms = at.tv_sec * 1000 + at.tv_nsec / 1000000, last = atomic_load(&read_at_ms);
    if (ms - last < 100 || !atomic_compare_exchange_strong(&read_at_ms, &last, ms)) return;
    atomic_store(&fsync_ms, number_in("fsync_ms"));
    atomic_store(&clock_s, number_in("clock_s"));
}

static void wait_for_disk(void) {
    refresh();
    usleep(atomic_load(&fsync_ms) * 1000);
}

int fsync(int fd) {
    wait_for_disk();
    return syscall(SYS_fsync, fd);
}

int fdatasync(int fd) {
    wait_for_disk();
    return syscall(SYS_fdatasync, fd);
}

int clock_gettime(clockid_t clock, struct timespec *at) {
    int result = syscall(SYS_clock_gettime, clock, at);
    if (result == 0 && clock == CLOCK_REALTIME) {
        refresh();
        at->tv_sec += atomic_load(&clock_s);
    }
    return result;
}
