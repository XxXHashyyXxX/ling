// Where a program that was built with a Ling compiler starts.
#ifndef _WIN32
#include <pthread.h>
#endif
void ling_start(void *base);
void ling_main(void);
void ling_exc_check(const char *at);
void ling_flush(void);

static void *run(void *unused) {
  int base;
  (void)unused;
  ling_start(&base);
  ling_main();
  ling_exc_check("");
  ling_flush();
  return 0;
}
int main(void) {
#ifndef _WIN32
  // deep recursion is normal in many languages, so the program gets a large stack;
  // the system only sets aside what is really used
  pthread_t t;
  pthread_attr_t a;
  pthread_attr_init(&a);
  if (pthread_attr_setstacksize(&a, (unsigned long)1 << 30) == 0 && pthread_create(&t, &a, run, 0) == 0) { pthread_join(t, 0); return 0; }
#endif
  run(0);
  return 0;
}
