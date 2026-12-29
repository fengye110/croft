volatile unsigned counter;
__attribute__((noinline)) unsigned inc(unsigned x) {
    counter = x + 1;
    return counter;
}
unsigned board_remap(unsigned x);
void start(void) {
    for (;;) counter = board_remap(inc(counter));
}
