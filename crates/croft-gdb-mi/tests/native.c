volatile int counter;
__attribute__((noinline)) void tick(void) {
    counter++;
}
int main(void) {
    for (;;) tick();
}
