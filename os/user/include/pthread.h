#ifndef _DCPU32_PTHREAD_H
#define _DCPU32_PTHREAD_H

#ifdef __cplusplus
extern "C" {
#endif

int pthread_atfork(void (*prepare)(void), void (*parent)(void), void (*child)(void));

#ifdef __cplusplus
}
#endif

#endif
