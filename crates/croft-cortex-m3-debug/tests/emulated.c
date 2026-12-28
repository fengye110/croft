// MPS2-AN385 only. This is a simulator fixture, not a board image.
typedef unsigned u32;
void reset(void);
void hardfault(void);
__attribute__((used,section(".vectors")))
const u32 vectors[] = {0x20004000, (u32)reset, 0, (u32)hardfault};
volatile u32 counter;
__attribute__((noinline)) void tick(void) {
    counter++;
}
void hardfault(void) {
    for (;;) __asm volatile("nop");
}
void reset(void) {
    counter=0;
    tick();
    tick();
    __asm volatile("udf #0");
    for (;;) {}
}
