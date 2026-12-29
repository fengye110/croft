__attribute__((noinline)) unsigned board_remap(unsigned x) {
    unsigned y = x ^ 0x55;
    return y + 3;
}
