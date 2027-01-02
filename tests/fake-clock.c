// The clocks of a machine that has slept, for a test. The system puts this library before its own one in a process:
// LD_PRELOAD names it on Linux, and DYLD_INSERT_LIBRARIES on macOS.
//
// $STUB/slept has the seconds that the machine has slept. The test can change it at any time. The clocks that go on
// during sleep are ahead by so much, and all others are as they are.
//
// Only the first process gets them, since this takes the variable out of the environment. On macOS, a program for
// another architecture cannot load the library and does not start with it, and those of the system are arm64e. System
// Integrity Protection takes the variable away from them, but it is not on everywhere.
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

#ifdef __APPLE__
#define NAMED_BY "DYLD_INSERT_LIBRARIES"
#else
#define NAMED_BY "LD_PRELOAD"
#endif

// Before `main`, so that the program never sees the variable and cannot pass it on
__attribute__((constructor)) static void stay_here(void) { unsetenv(NAMED_BY); }

// A separate advance of the wall clock leaves the difference between the sleep clocks alone.
static time_t offset(const char *name) {
  char path[1024], text[32] = "";
  const char *stub = getenv("STUB");
  if (!stub || snprintf(path, sizeof path, "%s/%s", stub, name) >= (int)sizeof path) return 0;
  int file = open(path, O_RDONLY | O_CLOEXEC);
  if (file < 0) return 0;
  ssize_t size = read(file, text, sizeof text - 1);
  close(file);
  return size > 0 ? (time_t)atoll(text) : 0;
}

#ifdef __APPLE__

static int fake_gettime(clockid_t clock, struct timespec *time) {
  int result = clock_gettime(clock, time); // the real one: what this library calls itself is not replaced
  int goes_on = clock == CLOCK_REALTIME || clock == CLOCK_MONOTONIC || clock == CLOCK_MONOTONIC_RAW;
  if (result == 0 && goes_on) time->tv_sec += offset("slept");
  if (result == 0 && clock == CLOCK_REALTIME) time->tv_sec += offset("ahead");
  if (result == 0 && clock == CLOCK_REALTIME) {
    time_t fixed = offset("fixed");
    if (fixed) time->tv_sec = fixed;
  }
  return result;
}

__attribute__((used, section("__DATA,__interpose"))) static const struct {
  const void *new, *old;
} replaced = {(const void *)fake_gettime, (const void *)clock_gettime};

#else
#include <sys/syscall.h>

int clock_gettime(clockid_t clock, struct timespec *time) {
  int result = (int)syscall(SYS_clock_gettime, clock, time);
  if (result == 0 && (clock == CLOCK_REALTIME || clock == CLOCK_BOOTTIME)) time->tv_sec += offset("slept");
  if (result == 0 && clock == CLOCK_REALTIME) time->tv_sec += offset("ahead");
  if (result == 0 && clock == CLOCK_REALTIME) {
    time_t fixed = offset("fixed");
    if (fixed) time->tv_sec = fixed;
  }
  return result;
}

#endif
