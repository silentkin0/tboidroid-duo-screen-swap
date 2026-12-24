/* See duo_backtrace.h. */
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <unwind.h>

#include "duo_backtrace.h"

struct walk { void **at; int n, max; };
static _Unwind_Reason_Code step(struct _Unwind_Context *c, void *arg) {
  struct walk *w = arg;
  uintptr_t pc = _Unwind_GetIP(c);
  if (w->n >= w->max) return _URC_END_OF_STACK;
  if (pc) w->at[w->n++] = (void *)pc;
  return _URC_NO_REASON;
}
int duo_backtrace(void **at, int max) {
  struct walk w = {at, 0, max};
  _Unwind_Backtrace(step, &w);
  return w.n;
}
void duo_backtrace_fd(void *const *at, int n, int fd) {
  for (int i = 0; i < n; ++i) {
    Dl_info d = {0};
    int known = dladdr(at[i], &d) && d.dli_fname;
    dprintf(fd, "%s(%s+0x%lx) [%p]\n", known ? d.dli_fname : "?", known && d.dli_sname ? d.dli_sname : "",
            known ? (unsigned long)((uintptr_t)at[i] - (uintptr_t)(d.dli_sname ? d.dli_saddr : d.dli_fbase)) : 0ul, at[i]);
  }
}
