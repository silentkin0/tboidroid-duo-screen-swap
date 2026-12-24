/* TboiDroid Duo: Android has backtrace() only from 13 on (API 33). A library that asks for it does not load at all before
 * that, and the app is for Android 11 and up: this is the port's own, for the crash reports. */
#ifndef DUO_BACKTRACE_H
#define DUO_BACKTRACE_H
#include <execinfo.h>
int duo_backtrace(void **at, int max);
void duo_backtrace_fd(void *const *at, int n, int fd);
#define backtrace duo_backtrace
#define backtrace_symbols_fd duo_backtrace_fd
#endif
