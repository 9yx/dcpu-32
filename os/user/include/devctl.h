#ifndef _DCPU32_DEVCTL_H
#define _DCPU32_DEVCTL_H

#include <stddef.h>

#define DCPU32_DCMD_TCGETATTR   1 /* struct termios, output */
#define DCPU32_DCMD_TCSETATTR   2 /* struct termios, input (TCSANOW) */
#define DCPU32_DCMD_TCGETWINSIZE 3 /* struct winsize, output */
#define DCPU32_DCMD_TCSETWINSIZE 4 /* struct winsize, input */

#ifdef __cplusplus
extern "C" {
#endif

int posix_devctl(int fd, int command, void *data, size_t bytes, int *device_info);

#ifdef __cplusplus
}
#endif

#endif
