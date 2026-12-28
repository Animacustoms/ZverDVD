/* After HybridMac's tools/hybrid/wine.c (bobaknabe, https://github.com/TheHandsomeShr3k/HybridMac, GPL-3.0-or-later): the
 * start with 4 KiB pages. The paths and the environment, which are there as well, are set by wine-arm64.sh here. */
#include <errno.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
extern char **environ;
/* start4k LOADER args...: replaces itself by the signed loader, with 4 KiB pages. */
int main(int argc, char **argv) {
    posix_spawnattr_t a; int r = ENOTSUP;
    if (argc < 2) return 2;
    posix_spawnattr_init(&a);
    posix_spawnattr_setflags(&a, POSIX_SPAWN_SETEXEC);
    if (__builtin_available(macOS 26.0, *)) r = posix_spawnattr_set_4k_page_size_np(&a);
    if (r) { fprintf(stderr, "4 KiB pages refused: %s\n", strerror(r)); return 4; }
    r = posix_spawn(NULL, argv[1], NULL, &a, argv + 1, environ);
    fprintf(stderr, "start: %s\n", strerror(r)); return 5;
}
