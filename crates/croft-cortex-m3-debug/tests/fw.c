volatile unsigned counter;
__attribute__((noinline)) unsigned inc(unsigned x) {
    counter = x + 1;
    return counter;
}
void start(void) {
    for (;;) inc(counter);
}
